//! Exact locked real fixture qualification of the private stopped Player path.
use super::*;
use crate::driver::PumpPolicy;
use crate::fixture::{fixture_sample_f32, wav_pcm16};
use crate::host::PluginHostProcessors;
use crate::import::{ImportRequest, import_local};
use crate::lowering::EngineConfig;
use crate::lowering::plan_playbacks;
use crate::resolver;
use crate::routing_engine::{RoutingControl, RoutingDeps, RoutingPrepare, RoutingRt};
use ruviform_plugin_core::ProcessStatus;
use ruviform_plugin_core::{AdapterIdentity, ArtifactSha256, L1ArtifactLaunch, PluginDescriptor};
use ruviform_plugin_host::{
    L1ArtifactLauncher, OutOfProcessIsolation, ProcessOutcomeProvenance, ProcessOutcomeSubstitution,
};
use ruviform_plugin_vst3::preset::PresetClassId;
use std::time::Duration;
use std::{env, fs};
use synvelis_project::{
    BuildBudget, ClipExtent, ClipPlacement, ClipPlayback, Command, ContentDigest,
    CounterIdGenerator, MediaDuration, MediaTimeValue, PlaybackMapping, PluginRef,
    ProjectController, ProjectId, ProjectOp, RuntimeClockEpochRef, RuntimeInstanceId,
    SourceFrame as ProjectSourceFrame, SourceRange, TimeAnchor,
    plugin_state::DirectoryPluginStateStore,
    preset_state::{PluginPresetStateRef, Vst3PresetStateLayout, Vst3PresetStateTarget},
};

const RATE: u32 = 48_000;
const BLOCK: usize = 256;
const FRAMES: usize = BLOCK * 40;
const LOOKAHEAD: usize = 2;

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        let p = synvelis_test_support::test_tmp_dir()
            .join(format!("syn1823-targeted-{}", std::process::id()));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn receipt(key: &str) -> (PathBuf, ArtifactSha256) {
    let path = PathBuf::from(env::var_os(key).expect(key))
        .canonicalize()
        .unwrap();
    let digest = ArtifactSha256::new(env::var(format!("{key}_SHA256")).unwrap()).unwrap();
    assert_eq!(
        ContentDigest::sha256(&fs::read(&path).unwrap()).to_string(),
        format!("sha256:{}", digest.as_str())
    );
    (path, digest)
}
fn descriptor() -> PluginDescriptor {
    let (a, b, c, d) = (
        0x7A3E_5C91u32,
        0x2D4F_8B36u32,
        0xE9A1_6C42u32,
        0xB5D8_3F07u32,
    );
    let mut bytes = [0u8; 16];
    if cfg!(target_os = "windows") {
        bytes[0..4].copy_from_slice(&a.to_le_bytes());
        bytes[4..6].copy_from_slice(&u16::try_from(b >> 16).unwrap().to_le_bytes());
        bytes[6..8].copy_from_slice(&u16::try_from(b & 0xffff).unwrap().to_le_bytes());
    } else {
        bytes[0..4].copy_from_slice(&a.to_be_bytes());
        bytes[4..8].copy_from_slice(&b.to_be_bytes());
    }
    bytes[8..12].copy_from_slice(&c.to_be_bytes());
    bytes[12..16].copy_from_slice(&d.to_be_bytes());
    let mut id = String::with_capacity(32);
    for byte in bytes {
        id.push(char::from_digit(u32::from(byte >> 4), 16).unwrap());
        id.push(char::from_digit(u32::from(byte & 0x0f), 16).unwrap());
    }
    PluginDescriptor {
        id: Box::leak(id.into_boxed_str()),
        name: "test_stateful_single",
        vendor: "Ruviform Test",
        version: "0.0.0",
        features: &["Fx"],
    }
}
fn fixture_state(value: f64) -> Vec<u8> {
    let mut blob = b"RFST".to_vec();
    blob.extend_from_slice(&2u32.to_le_bytes());
    blob.extend_from_slice(&value.to_le_bytes());
    let checksum = blob.iter().fold(0x811c_9dc5_u32, |h, b| {
        (h ^ u32::from(*b)).wrapping_mul(0x0100_0193)
    });
    blob.extend_from_slice(&checksum.to_le_bytes());
    let mut out = 20u32.to_le_bytes().to_vec();
    out.extend_from_slice(&blob);
    out.extend_from_slice(&0u32.to_le_bytes());
    out
}
fn apply(c: &mut ProjectController, op: ProjectOp) {
    c.apply(Command {
        expected_revision: c.live_revision(),
        op,
    })
    .unwrap();
}
fn build_project(root: &Path, d: PluginDescriptor) -> (Project, ProjectRevision, [ProcessorId; 2]) {
    let mut c = ProjectController::new(
        Project::new(ProjectId::new(1823), "targeted"),
        Box::new(CounterIdGenerator::new(1)),
    );
    for channel in 0..2 {
        let mut wav = wav_pcm16(2, RATE, FRAMES);
        let (frames, remainder) = wav[44..].as_chunks_mut::<4>();
        assert_eq!(remainder, [] as [u8; 0]);
        for frame in frames {
            let silent = (1 - channel) * 2;
            frame[silent..silent + 2].fill(0);
        }
        let path = root.join(format!("source-{channel}.wav"));
        fs::write(&path, wav).unwrap();
        let source_id = import_local(
            &mut c,
            &ImportRequest {
                path,
                staging_root: root.join("staging"),
                media_root: root.join("media"),
                resume: None,
            },
        )
        .unwrap()
        .commit
        .source_id;
        apply(
            &mut c,
            ProjectOp::AddTrack {
                name: format!("channel {channel}"),
            },
        );
        let track_id = *c.live().tracks.keys().next_back().unwrap();
        apply(&mut c, ProjectOp::AddTrackStrip { track_id });
        apply(&mut c, ProjectOp::AddLane { track_id });
        let lane_id = c.live().tracks[&track_id].lane_ids[0];
        let frames = i64::try_from(FRAMES).unwrap();
        apply(
            &mut c,
            ProjectOp::AddClip {
                lane_id,
                source_id,
                placement: ClipPlacement {
                    anchor: TimeAnchor::Absolute(MediaTimeValue::new(0, 1, RATE).unwrap()),
                    extent: ClipExtent::Absolute(MediaDuration::new(frames, 1, RATE).unwrap()),
                },
                playback: ClipPlayback {
                    source_region: SourceRange::try_new(
                        ProjectSourceFrame::new(0).unwrap(),
                        ProjectSourceFrame::new(frames).unwrap(),
                    )
                    .unwrap(),
                    mapping: PlaybackMapping::Natural,
                },
            },
        );
        let strip_id = c.live().routing.strip_of_track(track_id).unwrap().id;
        apply(
            &mut c,
            ProjectOp::InsertProcessor {
                strip_id,
                index: 0,
                name: "test_stateful_single".into(),
                binding: ProcessorBinding::Resolved(PluginRef {
                    descriptor: d.id.into(),
                    version: d.version.into(),
                    capability_revision: 0,
                }),
                sidechain_input: false,
            },
        );
    }
    let processors: Vec<_> = c.live().routing.processors.keys().copied().collect();
    let project = c.live().clone();
    project.validate_references().unwrap();
    (project, c.live_revision(), processors.try_into().unwrap())
}
fn request(id: u64, revision: ProjectRevision) -> RoutingCompileRequest {
    RoutingCompileRequest {
        request_id: RoutingBuildRequestId(id),
        expected_project_revision: revision,
        mode: BuildMode::Realtime,
        resource_budget: BuildBudget {
            max_nodes: 4096,
            max_connections: 16_384,
            max_frames: BLOCK,
        },
        runtime_instance: RuntimeInstanceId(1),
        device_clock_epoch: RuntimeClockEpochRef(1),
    }
}

fn staged_replacement() -> (Project, RoutingControl, RoutingRt, PreparedRouting) {
    let project = Project::new(ProjectId::new(1440), "live replacement");
    let revision = ProjectRevision(0);
    let config = EngineConfig {
        sample_rate: RATE,
        channels: 2,
        block_frames: BLOCK,
    };
    let (mut owner, mut rt) =
        RoutingEngine::new(config, RuntimeInstanceId(1), RuntimeClockEpochRef(1))
            .split_rt_ownership();
    let stage = |engine: &mut RoutingEngine, id, retain| {
        engine
            .prepare_inner(
                &request(id, revision),
                &project,
                revision,
                RoutingDeps {
                    canonical_of: &|_| None,
                    clips: Vec::new(),
                    inputs: Vec::new(),
                    engine_config_generation: 1,
                    source_format_generation: 1,
                },
                retain,
            )
            .unwrap()
            .expect_built()
    };

    let old = stage(&mut owner.engine, 1, false);
    let base = old.generation;
    owner.publish(old, &project, revision).unwrap();
    rt.process(11).unwrap();
    assert_eq!(
        owner.poll_activation().unwrap().observed_active_generation,
        Some(base)
    );
    let replacement = stage(&mut owner.engine, 2, true);
    (project, owner, rt, replacement)
}

#[test]
fn rt_split_replacement_counts_only_completed_new_master_blocks() {
    let (project, mut owner, mut rt, replacement) = staged_replacement();
    let base = replacement.base_generation;
    let revision = replacement.key.project_revision;
    let generation = replacement.generation;

    // Stop at the actual callback edges: the old master has run when the
    // control owner publishes, but its global progress is still outstanding.
    let ticket = rt.callback_clock.begin();
    rt.rt.process(13, &rt.ctx).unwrap();
    let pending = owner
        .engine
        .publish_with_precommit(replacement, &project, revision, base, || Ok::<_, ()>(()))
        .unwrap();
    rt.processed_frames.fetch_add(13, Ordering::Relaxed);
    rt.callback_clock.finish(ticket, true, 13);
    assert_eq!(owner.poll_activation(), Some(&pending));
    rt.process(0).unwrap();
    assert_eq!(owner.poll_activation(), Some(&pending));

    let ticket = rt.callback_clock.begin();
    rt.rt.process(17, &rt.ctx).unwrap();
    assert_eq!(owner.rt_status().active_generation, generation);
    assert_eq!(owner.poll_activation(), Some(&pending));
    rt.processed_frames.fetch_add(17, Ordering::Relaxed);
    rt.callback_clock.finish(ticket, true, 17);
    let receipt = owner.poll_activation().unwrap();
    assert_eq!(receipt.frames_observed, 17);
    assert_eq!(receipt.observed_active_generation, Some(generation));
    assert!(
        matches!(receipt.state, RoutingActivationState::Active { generation: g, .. } if g == generation)
    );
}

fn missing_preset(generation: u64) -> Rc<SplitPreset> {
    // The empty host has no such handle. This exercises missing-instance
    // accounting without relying on a child, IPC or wall-clock scheduling.
    Rc::new(SplitPreset {
        generation,
        processor: ProcessorId::new(1),
        endpoint: EndpointDetachToken::from_parts(1, 0, 1, 1),
        output: Cell::new(PresetAudioReadiness::Pending),
        host: Rc::new(RefCell::new(PluginHost::new())),
        handle: PluginHandle::new(0, 1),
        completed_at_publish: 0,
        progress: Cell::new(SplitProgress::Published),
        failure: Cell::new(None),
    })
}

#[test]
fn late_completions_never_clear_a_recorded_transport_loss() {
    let mut clean = ruviform_plugin_host::AudioCounterSnapshot::default();
    clean.submitted_blocks = 3;
    clean.completed_blocks = 3;
    // Warmup is counted as passthrough. A later Missing has that same
    // counter, so this condition is necessary but cannot prove activation.
    clean.passthrough_submits = 3;
    assert!(lossless_preset_audio(&clean));
    let mut failed = clean;
    failed.dropped_submits = 1;
    assert!(!lossless_preset_audio(&failed));
    failed = clean;
    failed.results_failed_observed = 1;
    assert!(!lossless_preset_audio(&failed));
    failed = clean;
    failed.results_dropped = 1;
    assert!(!lossless_preset_audio(&failed));
    failed = clean;
    failed.child_rejected_completions = 1;
    assert!(!lossless_preset_audio(&failed));
    failed = clean;
    failed.terminal_inflight_abandoned = 1;
    assert!(!lossless_preset_audio(&failed));
}

#[test]
fn first_due_output_must_fit_the_completed_master_window() {
    use ruviform_audio_plugin_bridge::ProcessOutcomeReport;
    use ruviform_plugin_core::ProcessResult;
    use ruviform_plugin_host::ProcessOutcomeProvenance;
    let pending = missing_preset(2);
    assert!(!pending.covered_by(768));
    let first = ProcessOutcomeReport {
        start: 512,
        frames: 256,
        provenance: ProcessOutcomeProvenance::Observed,
        result: ProcessResult::CONTINUE,
    };
    pending.output.set(PresetAudioReadiness::Observed(first));
    assert!(!pending.covered_by(512));
    assert!(!pending.covered_by(767));
    assert!(pending.covered_by(768));
    assert!(pending.covered_by(1024));
    pending
        .output
        .set(PresetAudioReadiness::Observed(ProcessOutcomeReport {
            start: u64::MAX,
            ..first
        }));
    assert!(!pending.covered_by(u64::MAX));
}

#[test]
fn rt_split_revoke_survives_a_rebuild_and_releases_capacity_once() {
    use crate::{
        FastControlBlockKind, FastControlDiscard, FastControlOutcome, FastControlWrite,
        ParamCatalog, PresetActivation, RoutingControlDispatch,
    };
    use ruviform_media_core::{MediaTime, TimeBase};
    use ruviform_plugin_core::ParamWriteMeans;
    use synvelis_project::{BeatPoint, ParameterTargetId};

    let (project, mut owner, _rt, replacement) = staged_replacement();
    let base = replacement.base_generation;
    let revision = replacement.key.project_revision;
    let generation = replacement.generation;
    let catalogs = ParamCatalog::default();
    let mut dispatch = RoutingControlDispatch::attach(&mut owner, base, &project, &catalogs)
        .unwrap()
        .with_queue_capacity(1);
    let write = FastControlWrite {
        target: ParameterTargetId::new(1),
        value: 0.375,
        means: ParamWriteMeans::TimedEvent,
        position: MediaTime::new(0, TimeBase::new(1, RATE).unwrap()),
        project_revision: revision,
        transport_generation: None,
    };
    let enqueue = |d: &mut RoutingControlDispatch| d.fast_control(&project, write.clone(), None);
    assert_eq!(
        enqueue(&mut dispatch),
        FastControlOutcome::Queued { depth: 1 }
    );
    let lost = missing_preset(base);
    dispatch.split_preset = Some(Rc::clone(&lost));
    {
        let _busy = lost.host.borrow_mut();
        assert_eq!(dispatch.preset_activation(), PresetActivation::Pending);
        assert!(matches!(
            dispatch.clear_midi_plan(&project, ProcessorId::new(1)),
            Err(crate::MidiStageError::PresetActivationPending)
        ));
        assert!(matches!(
            dispatch.restart_clock(256, Some(base)),
            Err(crate::ClockRestartError::RetainedCursorRequiresRebuild)
        ));
        assert_eq!(dispatch.queue_depth(), 1);
    }
    assert_eq!(dispatch.preset_activation(), PresetActivation::Failed);
    assert!(matches!(
        dispatch.clear_midi_plan(&project, ProcessorId::new(1)),
        Err(crate::MidiStageError::NoSurface)
    ));
    assert!(lost.failed());
    owner
        .engine
        .publish_with_precommit(replacement, &project, revision, base, || Ok::<_, ()>(()))
        .unwrap();
    dispatch
        .sync(&mut owner, generation, &project, &catalogs)
        .unwrap();
    assert_eq!(dispatch.preset_activation(), PresetActivation::Ready);
    assert_eq!(
        enqueue(&mut dispatch),
        FastControlOutcome::Blocked(FastControlBlockKind::QueueFull)
    );

    let tick = |d: &mut RoutingControlDispatch| {
        d.tick(
            &project,
            BeatPoint::new(0, 1).unwrap(),
            write.position,
            None,
        )
    };
    let first = tick(&mut dispatch);
    assert!(first.gated);
    assert_eq!(first.generation, generation);
    assert_eq!((first.queue_delivered, first.queue_dropped), (0, 1));
    assert_eq!(
        first.queue_revoked,
        [FastControlDiscard {
            generation: base,
            accepted_generation: base,
            reason: crate::FastControlDiscardReason::PluginUnavailable,
            write: write.clone(),
        }]
    );
    assert_eq!(
        enqueue(&mut dispatch),
        FastControlOutcome::Queued { depth: 1 }
    );
    let again = tick(&mut dispatch);
    assert_eq!((again.queue_delivered, again.queue_dropped), (0, 0));
    assert_eq!(again.queue_revoked, []);
    assert_eq!(dispatch.queue_depth(), 1);
}

#[test]
fn rt_split_drop_identifies_both_the_admitting_and_draining_generations() {
    use crate::{
        FastControlDiscard, FastControlDiscardReason, FastControlOutcome, FastControlWrite,
        ParamCatalog, RoutingControlDispatch,
    };
    use ruviform_media_core::{MediaTime, TimeBase, TransportGeneration};
    use ruviform_plugin_core::ParamWriteMeans;
    use synvelis_project::{BeatPoint, ParameterTargetId};

    let (project, mut owner, mut rt, replacement) = staged_replacement();
    let base = replacement.base_generation;
    let generation = replacement.generation;
    let revision = replacement.key.project_revision;
    let catalogs = ParamCatalog::default();
    let mut dispatch =
        RoutingControlDispatch::attach(&mut owner, base, &project, &catalogs).unwrap();
    let write = FastControlWrite {
        target: ParameterTargetId::new(17),
        value: 0.625,
        means: ParamWriteMeans::TimedEvent,
        position: MediaTime::new(257, TimeBase::new(1, RATE).unwrap()),
        project_revision: revision,
        transport_generation: Some(TransportGeneration::new(11)),
    };
    assert_eq!(
        dispatch.fast_control(&project, write.clone(), None),
        FastControlOutcome::Queued { depth: 1 }
    );
    owner
        .engine
        .publish_with_precommit(replacement, &project, revision, base, || Ok::<_, ()>(()))
        .unwrap();
    dispatch
        .sync(&mut owner, generation, &project, &catalogs)
        .unwrap();
    let position = write.position;
    let tick = |dispatch: &mut RoutingControlDispatch, active| {
        dispatch.tick(
            &project,
            BeatPoint::new(0, 1).unwrap(),
            position,
            Some(active),
        )
    };
    let pending = tick(&mut dispatch, owner.rt_status().active_generation);
    assert!(pending.gated);
    assert_eq!(pending.queue_revoked, []);
    assert_eq!(dispatch.queue_depth(), 1);
    rt.process(17).unwrap();
    assert_eq!(
        owner.poll_activation().unwrap().observed_active_generation,
        Some(generation)
    );
    let active = owner.rt_status().active_generation;
    assert_ne!(base, active);
    let result = tick(&mut dispatch, active);
    assert_eq!(
        (
            result.queue_delivered,
            result.queue_dropped,
            result.queue_retained
        ),
        (0, 1, 0)
    );
    assert_eq!(
        result.queue_revoked,
        [FastControlDiscard {
            accepted_generation: base,
            generation,
            reason: FastControlDiscardReason::UnboundTarget,
            write,
        }]
    );
    assert_eq!(tick(&mut dispatch, active).queue_revoked, []);
}

#[test]
fn rt_missing_split_preset_retires_without_overwriting_a_later_refusal() {
    let (project, mut owner, mut rt, replacement) = staged_replacement();
    let base = replacement.base_generation;
    let revision = replacement.key.project_revision;
    let generation = replacement.generation;
    owner
        .engine
        .publish_with_precommit(replacement, &project, revision, base, || Ok::<_, ()>(()))
        .unwrap();
    let lost = missing_preset(generation);
    owner.engine.ledger.split_preset = Some(Rc::clone(&lost));
    let ticket = rt.callback_clock.begin();
    rt.rt.process(17, &rt.ctx).unwrap();
    let failure = owner.poll_activation().unwrap();
    assert_eq!(failure.fault, Some(RoutingFault::PluginUnavailable));
    assert_eq!(failure.last_good_generation, Some(base));
    assert_eq!(failure.frames_observed, 0);
    assert!(lost.failed());
    assert_eq!(lost.completed_generation(), None);

    let stale = request(3, ProjectRevision(1));
    let result = owner.prepare(
        &stale,
        &project,
        revision,
        RoutingDeps {
            canonical_of: &|_| None,
            clips: Vec::new(),
            inputs: Vec::new(),
            engine_config_generation: 1,
            source_format_generation: 1,
        },
    );
    assert!(matches!(result, Err(RoutingFault::StaleProjectSnapshot)));
    let refusal = owner.receipt().unwrap().clone();
    assert_eq!(refusal.request_id, Some(stale.request_id));
    rt.processed_frames.fetch_add(17, Ordering::Relaxed);
    rt.callback_clock.finish(ticket, true, 17);
    assert_eq!(owner.poll_activation(), Some(&refusal));
    assert_eq!(lost.completed_generation(), Some(generation));
    assert_eq!(owner.engine.ledger.last_good_generation, Some(base));
    assert!(owner.engine.ledger.pending.is_none());
}

#[expect(clippy::too_many_arguments)] // Exact current owner and independently resolved runner/module receipts.
fn initial_engine(
    project: &Project,
    revision: ProjectRevision,
    media: &Path,
    d: PluginDescriptor,
    runner: &Path,
    module: &Path,
    artifact: &ArtifactSha256,
    store: &Rc<DirectoryPluginStateStore>,
) -> (RoutingEngine, Rc<RefCell<PluginHost>>) {
    let launch = L1ArtifactLaunch::new(
        module.to_owned(),
        artifact.clone(),
        AdapterIdentity::new("vst3").unwrap(),
    );
    let mut spec =
        L1ArtifactLauncher::new(d, runner.as_os_str().to_owned(), launch).out_of_process_spec();
    assert_eq!(spec.isolation, OutOfProcessIsolation::Bundled);
    spec.lookahead_blocks = u32::try_from(LOOKAHEAD).unwrap();
    let mut plugin_host = PluginHost::new();
    plugin_host.register_out_of_process(spec).unwrap();
    let mut owner = PluginHostProcessors::new(plugin_host);
    owner.set_preset_state_store(store.clone());
    let actual_host = owner.host();
    let engine = EngineConfig {
        sample_rate: RATE,
        channels: 2,
        block_frames: BLOCK,
    };
    let canonical = |source_id| resolver::canonical_format(project, source_id, media).ok();
    let (plans, skipped) = plan_playbacks(project, &canonical, &engine);
    assert_eq!(skipped, []);
    assert_eq!(plans.len(), 2);
    let prefetch = ruviform_media_reader::PrefetchConfig {
        block_frames: BLOCK,
        block_count: 8,
        channels: 2,
        sample_rate: RATE,
    };
    let clips = plans
        .iter()
        .map(|plan| resolver::prepare(project, plan.source_id, media, &prefetch).unwrap())
        .collect();
    let mut runtime = RoutingEngine::new(engine, RuntimeInstanceId(1), RuntimeClockEpochRef(1));
    runtime.set_processor_host(Box::new(owner));
    let RoutingPrepare::Built(prepared) = runtime
        .prepare(
            &request(1, revision),
            project,
            revision,
            RoutingDeps {
                canonical_of: &canonical,
                clips,
                inputs: Vec::new(),
                engine_config_generation: 1,
                source_format_generation: 1,
            },
        )
        .unwrap()
    else {
        panic!("new actual engine")
    };
    runtime.publish(*prepared, project, revision).unwrap();
    (runtime, actual_host)
}
fn block(engine: &mut RoutingEngine) -> Vec<Vec<f32>> {
    std::thread::sleep(Duration::from_millis(20));
    engine.run(1, PumpPolicy::Every(1)).unwrap().pcm
}
fn handle(engine: &RoutingEngine, g: u64, p: ProcessorId) -> PluginHandle {
    engine
        .plugin_state_handles(g)
        .iter()
        .find(|h| h.processor == p)
        .unwrap()
        .handle
}
fn state(host: &Rc<RefCell<PluginHost>>, handle: PluginHandle) -> Vec<u8> {
    let HostReply::State { bytes } = host
        .borrow_mut()
        .execute(HostCommand::SaveState { handle })
        .unwrap()
    else {
        panic!("real state receipt")
    };
    bytes
}
fn candidate(project: &Project, target: ProcessorId, r: PluginPresetStateRef) -> Project {
    let mut p = project.clone();
    p.plugin_instances
        .instances
        .get_mut(&target)
        .unwrap()
        .authored_state = Some(r);
    p.validate_references().unwrap();
    p
}
fn assert_pcm(plane: &[f32], channel: usize, start: usize, gain: f32) {
    assert_eq!(plane.len(), BLOCK);
    for (i, x) in plane.iter().enumerate() {
        assert_eq!(
            x.to_bits(),
            (fixture_sample_f32(channel, start + i) * gain).to_bits(),
            "channel {channel}, source {}",
            start + i
        );
    }
}
fn assert_same_pcm(a: &[f32], b: &[f32]) {
    assert_eq!(
        a.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
        b.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
    );
}

fn live_connection(
    engine: &RoutingEngine,
    generation: u64,
    processor: ProcessorId,
) -> &RetainedConnection {
    engine.connections[&generation]
        .iter()
        .find(|c| c.processor == processor)
        .unwrap()
}

// Independently observe the pinned upstream physical-call receipt rather
// than inferring a retained scheduler cursor from the graph generation.
fn assert_outcomes(
    engine: &mut RoutingEngine,
    generation: u64,
    processor: ProcessorId,
    start: u64,
    blocks: usize,
    warmup: usize,
) {
    let connection = engine
        .connections
        .get_mut(&generation)
        .unwrap()
        .iter_mut()
        .find(|c| c.processor == processor)
        .unwrap();
    let batch = connection
        .control
        .as_mut()
        .unwrap()
        .drain_process_outcomes_with_loss();
    assert_eq!(batch.outcome_overflows_before, 0);
    assert_eq!(batch.outcome_overflows_after, 0);
    assert_eq!(batch.outcomes.len(), blocks);
    for (index, outcome) in batch.outcomes.iter().enumerate() {
        let frame = start + u64::try_from(index * BLOCK).unwrap();
        assert_eq!(outcome.start, frame);
        assert_eq!(usize::try_from(outcome.frames).unwrap(), BLOCK);
        assert_ne!(outcome.result.status, ProcessStatus::Error);
        if index < warmup {
            assert_eq!(
                outcome.provenance,
                ProcessOutcomeProvenance::Substituted(ProcessOutcomeSubstitution::LatencyWarmup)
            );
        } else {
            assert_eq!(outcome.provenance, ProcessOutcomeProvenance::Observed);
        }
    }
}

#[test]
#[ignore = "requires locked real generic L1 VST3 artifact and runner"]
#[expect(clippy::too_many_lines)] // One independent, continuous real-PCM source/host lifetime.
fn real_targeted_preset_reuses_only_the_nontarget_and_its_actual_pcm() {
    let lock =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.lock")).unwrap();
    let rf = env::var("SYNVELIS_TARGETED_RF_REVISION").unwrap();
    let revisions: Vec<_> = lock
        .lines()
        .filter(|l| l.contains("git+https://github.com/scarecrow173/ruviform.git#"))
        .collect();
    assert_eq!(revisions.len(), 45);
    assert!(revisions.iter().all(|l| l.ends_with(&format!("{rf}\""))));
    let scratch = Scratch::new();
    let d = descriptor();
    let (runner, _) = receipt("SYNVELIS_TARGETED_VST3_RUNNER");
    let (module, artifact) = receipt("SYNVELIS_TARGETED_VST3_ARTIFACT");
    let (project, rev, [target, non_target]) = build_project(&scratch.0, d);
    let next = ProjectRevision(rev.0 + 1);
    let target_owner = &project.plugin_instances.instances[&target];
    let target_state = Vst3PresetStateTarget {
        project_id: project.project_id,
        processor: target,
        instance: target_owner.id,
        plugin: target_owner.plugin.clone(),
        artifact_digest: format!("sha256:{}", artifact.as_str()).parse().unwrap(),
        class_id: PresetClassId::from_native_descriptor_id(d.id).unwrap().0,
        layout: Vst3PresetStateLayout::Single,
    };
    let mut store = DirectoryPluginStateStore::create(scratch.0.join("plugin-state")).unwrap();
    let bytes = fixture_state(0.5);
    let good = PluginPresetStateRef::stage(&mut store, target_state.clone(), &bytes).unwrap();
    let mut malformed = bytes.clone();
    malformed[23] ^= 1;
    let bad = PluginPresetStateRef::stage(&mut store, target_state, &malformed).unwrap();
    let good = candidate(&project, target, good);
    let bad = candidate(&project, target, bad);
    let store = Rc::new(store);
    let media = scratch.0.join("media");
    let (mut engine, host) = initial_engine(
        &project, rev, &media, d, &runner, &module, &artifact, &store,
    );
    let (mut reference, _reference_host) = initial_engine(
        &project, rev, &media, d, &runner, &module, &artifact, &store,
    );
    for i in 0..(LOOKAHEAD + 4) {
        let expected = block(&mut reference);
        let actual = block(&mut engine);
        for ch in 0..2 {
            assert_same_pcm(&actual[ch], &expected[ch]);
            if i >= LOOKAHEAD {
                assert_pcm(&actual[ch], ch, (i - LOOKAHEAD) * BLOCK, 1.0);
            } else {
                assert!(actual[ch].iter().all(|v| v.to_bits() == 0));
            }
        }
    }
    engine.stop();
    reference.stop();
    let old = engine.graph.generation();
    let old_target = handle(&engine, old, target);
    let retained = handle(&engine, old, non_target);
    assert_ne!(old_target, retained);
    let old_target_bytes = state(&host, old_target);
    let retained_bytes = state(&host, retained);
    let cursor = engine.cursor;
    let retained_lease = Rc::as_ptr(&live_connection(&engine, old, non_target).lease);
    let retained_endpoint = live_connection(&engine, old, non_target)
        .control
        .as_ref()
        .unwrap()
        .endpoint_detach_token()
        .unwrap();
    assert_outcomes(&mut engine, old, target, 0, LOOKAHEAD + 4, LOOKAHEAD);
    assert_outcomes(&mut engine, old, non_target, 0, LOOKAHEAD + 4, LOOKAHEAD);
    let producer_ptr = engine.producers.as_ptr();
    let handle_ptr = engine.handles.as_ptr();
    let nonces = engine.seek_nonces.clone();
    let drains = engine.drain_nonces.clone();
    let stats = engine.stats.clone();
    let counts: Vec<_> = nonces
        .iter()
        .zip(&drains)
        .map(|(n, d)| (n.load(Ordering::Relaxed), d.load(Ordering::Relaxed)))
        .collect();
    let prior = engine.prior_targeted_witness(&project, rev, &host).unwrap();
    assert!(matches!(
        engine.prepare_targeted_preset(
            &request(2, next),
            &project,
            rev,
            &bad,
            target,
            &media,
            &host
        ),
        Err(ReuseRefusal::Candidate(_))
    ));
    assert_eq!(engine.graph.generation(), old);
    let prep = engine
        .prepare_targeted_preset(
            &request(3, next),
            &project,
            rev,
            &good,
            target,
            &media,
            &host,
        )
        .unwrap();
    let abandoned = prep.target.state_handle.unwrap();
    assert!(matches!(
        engine.publish_targeted_preset(prep, &project, rev, &good, &host, || Err("caller refusal")),
        Err(ReusePublishError::Precommit("caller refusal"))
    ));
    assert_eq!(host.borrow().lifecycle_state(abandoned), None);
    assert_eq!(engine.graph.generation(), old);
    assert_eq!(engine.cursor, cursor);
    assert_eq!(
        engine
            .prior_targeted_witness(&project, rev, &host)
            .unwrap()
            .attachments,
        prior.attachments
    );
    assert_eq!(state(&host, old_target), old_target_bytes);
    assert_eq!(state(&host, retained), retained_bytes);
    let mut unrelated = good.clone();
    unrelated.name.push('!');
    assert!(matches!(
        engine.prepare_targeted_preset(
            &request(4, next),
            &project,
            rev,
            &unrelated,
            target,
            &media,
            &host
        ),
        Err(ReuseRefusal::Boundary)
    ));
    assert!(matches!(
        engine.prepare_targeted_preset(
            &request(5, rev),
            &project,
            rev,
            &good,
            target,
            &media,
            &host
        ),
        Err(ReuseRefusal::Boundary)
    ));
    let prep = engine
        .prepare_targeted_preset(
            &request(6, next),
            &project,
            rev,
            &good,
            target,
            &media,
            &host,
        )
        .unwrap();
    let new = prep.target.state_handle.unwrap();
    let receipt = engine
        .publish_targeted_preset(prep, &project, rev, &good, &host, || Ok::<_, &str>(()))
        .unwrap();
    let generation = receipt.published_generation.unwrap();
    assert_ne!(new, old_target);
    assert_eq!(handle(&engine, generation, non_target), retained);
    assert_eq!(
        Rc::as_ptr(&live_connection(&engine, generation, non_target).lease),
        retained_lease
    );
    assert_eq!(
        live_connection(&engine, generation, non_target)
            .control
            .as_ref()
            .unwrap()
            .endpoint_detach_token(),
        Some(retained_endpoint)
    );
    assert_eq!(handle(&engine, generation, target), new);
    assert_eq!(engine.graph.status().snapshot().active_generation, old);
    assert_eq!(
        host.borrow().lifecycle_state(old_target),
        Some(LifecycleState::Processing)
    );
    assert_eq!(state(&host, new), bytes);
    assert_eq!(engine.cursor, cursor);
    assert_eq!(engine.producers.as_ptr(), producer_ptr);
    assert_eq!(engine.handles.as_ptr(), handle_ptr);
    for (i, (n, d)) in nonces.iter().zip(&drains).enumerate() {
        assert!(Arc::ptr_eq(n, &engine.seek_nonces[i]));
        assert!(Arc::ptr_eq(d, &engine.drain_nonces[i]));
        assert!(Arc::ptr_eq(&stats[i].1, &engine.stats[i].1));
        assert_eq!(
            (n.load(Ordering::Relaxed), d.load(Ordering::Relaxed)),
            counts[i]
        );
    }
    for i in 0..(LOOKAHEAD + 4) {
        let expected = block(&mut reference);
        let actual = block(&mut engine);
        assert_same_pcm(&actual[1], &expected[1]);
        let frame = (LOOKAHEAD + 4 + i - LOOKAHEAD) * BLOCK;
        assert_pcm(&actual[1], 1, frame, 1.0);
        if i >= LOOKAHEAD {
            assert_pcm(&actual[0], 0, frame, 0.5);
        } else {
            assert!(actual[0].iter().all(|v| v.to_bits() == 0));
        }
        if i == 0 {
            assert_eq!(
                engine.graph.status().snapshot().active_generation,
                generation
            );
            assert!(
                matches!(engine.receipt().unwrap().state,RoutingActivationState::Active{generation:g,..} if g==generation)
            );
            assert_eq!(host.borrow().lifecycle_state(old_target), None);
        }
    }
    assert_eq!(
        host.borrow().lifecycle_state(retained),
        Some(LifecycleState::Processing)
    );
    assert_eq!(state(&host, retained), retained_bytes);
    assert_eq!(state(&host, new), bytes);
    assert_outcomes(
        &mut engine,
        generation,
        non_target,
        cursor,
        LOOKAHEAD + 4,
        0,
    );
    assert_outcomes(&mut engine, generation, target, 0, LOOKAHEAD + 4, LOOKAHEAD);
}

//! VCS-W06 input-boundary production RT acceptance (synvelis#954).
//!
//! The production semantic lowering emits each declared
//! [`SemanticInput`] as a processor-less `NodeKind::Source` whose
//! output port lands in `PreparedPlan::inputs`; the non-RT control
//! half vends the generation-scoped [`LiveInputBinding`]s and the
//! callback thread feeds them through [`RoutingInputDriver`] →
//! `RoutingRt::input_writer` while the same production
//! `ProjectSession` owns the write/merge operation. The PCM oracle is
//! the deterministic clip-fixture law summed with the deterministic
//! live-input law at the strip fan-in — not engine-internal evidence.

use std::alloc::System;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ruviform_media_reader::PrefetchConfig;
use ruviform_ui::BackendReport;
use stats_alloc::{INSTRUMENTED_SYSTEM, Stats, StatsAlloc};

use synvelis_app::{
    SessionEngineConfig, SessionRoutingCallback, SessionRoutingControl, SynvelisApp,
    compose_split_routing_engine,
};
use synvelis_player::PortId;
use synvelis_player::fixture::{fixture_sample_f32, write_fixture};
use synvelis_player::import::{ImportRequest, import_local};
use synvelis_player::routing_input::{BoundInputFeed, InputPcmFeed, RoutingInputDriver};
use synvelis_player::routing_lower::{LiveInputBinding, SemanticInput};
use synvelis_project::diff::{ComparisonDomain, ComparisonDomains};
use synvelis_project::merge::{
    ConflictSelection, MergeBudget, MergeInput, MergePlan, MergePlanSource, PinnedMergeInput,
    ResolveIntent, ResolveOutcome, ResolveServices, plan_merge, resolve_merge,
};
use synvelis_project::{
    ApplyJournal, ApplyJournalError, ApplyJournalRecord, ApplyJournalState, BuildBudget, BuildMode,
    ClipExtent, ClipId, ClipPlacement, ClipPlayback, ContentDigest, ImmutableSnapshot,
    InMemoryApplyJournal, MediaDuration, MediaTimeValue, PlaybackMapping, Project, ProjectOp,
    ProjectRevision, RoutingActivationState, RuntimeClockEpochRef, RuntimeInstanceId,
    SnapshotCancel, SnapshotResolver, SourceFrame, SourceId, SourceRange, StripId, StripOwner,
    TimeAnchor, TrackId,
};
use synvelis_workspace::{EnginePort, ProjectSession};

#[global_allocator]
static ALLOC: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

const BLOCK_FRAMES: usize = 256;
const WARM_BLOCKS: usize = 8;
const MEASURED_BLOCKS: usize = 64;
const TOTAL_BLOCKS: usize = WARM_BLOCKS + MEASURED_BLOCKS;
const TOTAL_FRAMES: usize = TOTAL_BLOCKS * BLOCK_FRAMES;
const CHANNELS: usize = 2;

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

fn capture(project: &Project) -> ImmutableSnapshot {
    SnapshotResolver::new()
        .capture_project(project, ProjectRevision(0), &SnapshotCancel::new(), None)
        .unwrap()
}

struct PinnedPlan {
    snapshots: [ImmutableSnapshot; 3],
    domains: ComparisonDomains,
    plan: MergePlan,
}

impl PinnedPlan {
    fn new(snapshots: [ImmutableSnapshot; 3], domains: &[ComparisonDomain]) -> Self {
        let domains = ComparisonDomains(domains.iter().copied().collect());
        let plan = plan_merge(&Self::input(&snapshots, &domains)).unwrap();
        Self {
            snapshots,
            domains,
            plan,
        }
    }

    fn input<'a>(
        snapshots: &'a [ImmutableSnapshot; 3],
        domains: &ComparisonDomains,
    ) -> MergeInput<'a> {
        let [base, ours, theirs] = snapshots;
        MergeInput {
            base,
            ours,
            theirs,
            domains: domains.clone(),
            budget: MergeBudget::default(),
        }
    }

    fn intent(&self, choice: ConflictSelection) -> Result<ResolveIntent, ResolveOutcome> {
        let plan_digest = self.plan.digest();
        let projection = resolve_merge(self, plan_digest, &SnapshotCancel::new())?;
        assert_eq!(projection.conflicts().len(), 1);
        Ok(ResolveIntent {
            plan_digest,
            selections: [(0, choice)].into(),
            expected_project_revision: ProjectRevision(0),
            expected_target_fingerprint: projection.expected_target_fingerprint()?,
            approval_ticket: "w06-input-merge-approval".into(),
        })
    }
}

impl MergePlanSource for PinnedPlan {
    fn load(&self, digest: ContentDigest) -> Option<PinnedMergeInput<'_>> {
        (digest == self.plan.digest()).then(|| PinnedMergeInput {
            plan: &self.plan,
            input: Self::input(&self.snapshots, &self.domains),
        })
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = synvelis_test_support::test_tmp_dir().join(format!(
        "synvelis-vcsw06-input-{}-{}-{}",
        name,
        std::process::id(),
        TEST_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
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

fn session_config(media_root: PathBuf) -> SessionEngineConfig {
    SessionEngineConfig {
        media_root,
        engine: synvelis_player::lowering::EngineConfig {
            sample_rate: 48_000,
            channels: u16::try_from(CHANNELS).unwrap(),
            block_frames: BLOCK_FRAMES,
        },
        prefetch: PrefetchConfig {
            block_frames: BLOCK_FRAMES,
            block_count: TOTAL_BLOCKS + 8,
            channels: CHANNELS,
            sample_rate: 48_000,
        },
        budget: BuildBudget {
            max_nodes: 4_096,
            max_connections: 16_384,
            max_frames: 512,
        },
        mode: BuildMode::Realtime,
        runtime_instance: RuntimeInstanceId(1),
        device_clock_epoch: RuntimeClockEpochRef(1),
        engine_config_generation: 1,
    }
}

fn session_apply(session: &mut ProjectSession, op: ProjectOp) -> ProjectRevision {
    let expected = session.revision();
    session.apply(op, expected).unwrap()
}

fn add_track_strip(session: &mut ProjectSession) -> (TrackId, synvelis_project::LaneId) {
    session_apply(
        session,
        ProjectOp::AddTrack {
            name: "local lead".into(),
        },
    );
    let track = *session.project().tracks.keys().next_back().unwrap();
    session_apply(session, ProjectOp::AddTrackStrip { track_id: track });
    session_apply(session, ProjectOp::AddLane { track_id: track });
    let lane = *session.project().tracks[&track].lane_ids.last().unwrap();
    (track, lane)
}

fn add_clip(
    session: &mut ProjectSession,
    lane: synvelis_project::LaneId,
    source: SourceId,
    start: u64,
    end: u64,
    offset: i64,
) -> ClipId {
    session_apply(
        session,
        ProjectOp::AddClip {
            lane_id: lane,
            source_id: source,
            placement: media_placement(start, end, 48_000),
            playback: natural_playback(offset, i64::try_from(end - start).unwrap()),
        },
    );
    *session.project().clips.keys().next_back().unwrap()
}

/// The track's strip id — looked up semantically so the declared
/// [`SemanticInput`] targets the same strip the clip feeds.
fn track_strip_id(project: &Project, track: TrackId) -> StripId {
    project
        .routing
        .strips
        .values()
        .find(|strip| strip.owner == StripOwner::Track(track))
        .map(|strip| strip.id)
        .expect("track strip exists")
}

fn wait_flag(flag: &AtomicBool, label: &str) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !flag.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline, "timed out waiting for {label}");
        thread::yield_now();
    }
}

/// Deterministic live-input PCM law — distinct from the clip fixture
/// so the summed oracle attributes every output sample. f32-exact:
/// the denominator is a power of two and every term stays inside the
/// mantissa.
fn input_sample_f32(channel: usize, frame: usize) -> f32 {
    let value = frame
        .wrapping_mul(31)
        .wrapping_add(channel.wrapping_mul(17))
        .wrapping_add(11)
        % 2048;
    f32::from(u16::try_from(value).unwrap()) / 1024.0 - 1.0
}

/// Test-side [`InputPcmFeed`]: replays the deterministic input law
/// from frame 0 — the production seam's oracle source, not a device.
struct FixtureInputFeed {
    next_frame: usize,
    block_base: usize,
}

impl FixtureInputFeed {
    fn new() -> Self {
        Self {
            next_frame: 0,
            block_base: 0,
        }
    }
}

impl InputPcmFeed for FixtureInputFeed {
    fn begin_block(&mut self, frames: usize) {
        self.block_base = self.next_frame;
        self.next_frame += frames;
    }

    fn pull_channel(&mut self, channel: usize, dst: &mut [f32]) {
        for (index, sample) in dst.iter_mut().enumerate() {
            *sample = input_sample_f32(channel, self.block_base + index);
        }
    }
}

fn process_driven_block(
    driver: &mut RoutingInputDriver<'_>,
    device_in: PortId,
    pcm: &mut [Vec<f32>],
    block: usize,
) {
    driver
        .process_block(BLOCK_FRAMES)
        .expect("driver process_block");
    let output = driver
        .rt()
        .output_reader(device_in)
        .expect("master output boundary");
    let start = block * BLOCK_FRAMES;
    for (channel, pcm_channel) in pcm.iter_mut().enumerate().take(CHANNELS) {
        pcm_channel[start..start + BLOCK_FRAMES]
            .copy_from_slice(&output.data.channel(channel).unwrap()[..BLOCK_FRAMES]);
    }
}

struct CallbackObservations {
    total_blocks: usize,
    measured_blocks: usize,
    total_frames: usize,
    allocation_delta: Stats,
    pcm: Vec<Vec<f32>>,
}

fn callback_worker(
    mut callback: SessionRoutingCallback,
    device_in: PortId,
    inputs: Vec<LiveInputBinding>,
    warm_done: &AtomicBool,
    pending_entered: &AtomicBool,
    measured_done: &AtomicBool,
) -> CallbackObservations {
    let feeds = inputs
        .into_iter()
        .map(|binding| BoundInputFeed::new(binding.out_port, FixtureInputFeed::new()))
        .collect();
    let mut pcm = vec![vec![0.0_f32; TOTAL_FRAMES]; CHANNELS];
    {
        let mut driver = RoutingInputDriver::new(callback.rt(), feeds);
        for block in 0..WARM_BLOCKS {
            process_driven_block(&mut driver, device_in, &mut pcm, block);
        }
        warm_done.store(true, Ordering::Release);
        wait_flag(pending_entered, "merge journal Pending");

        let allocation_start = INSTRUMENTED_SYSTEM.stats();
        for block in WARM_BLOCKS..TOTAL_BLOCKS {
            process_driven_block(&mut driver, device_in, &mut pcm, block);
        }
        let allocation_end = INSTRUMENTED_SYSTEM.stats();
        measured_done.store(true, Ordering::Release);

        CallbackObservations {
            total_blocks: TOTAL_BLOCKS,
            measured_blocks: MEASURED_BLOCKS,
            total_frames: TOTAL_FRAMES,
            allocation_delta: allocation_end - allocation_start,
            pcm,
        }
    }
}

struct PendingGate {
    inner: InMemoryApplyJournal,
    pending_entered: Arc<AtomicBool>,
    measured_done: Arc<AtomicBool>,
    pending_writes: u64,
}

impl ApplyJournal for PendingGate {
    fn load(&mut self, key: &str) -> Result<Option<ApplyJournalRecord>, ApplyJournalError> {
        self.inner.load(key)
    }

    fn store(&mut self, record: ApplyJournalRecord) -> Result<(), ApplyJournalError> {
        let pending = matches!(record.state, ApplyJournalState::Pending);
        self.inner.store(record)?;
        if pending {
            self.pending_writes += 1;
            self.pending_entered.store(true, Ordering::Release);
            let deadline = Instant::now() + Duration::from_secs(20);
            while !self.measured_done.load(Ordering::Acquire) {
                if Instant::now() >= deadline {
                    return Err(ApplyJournalError::Io(
                        "callback did not complete the measured Pending window".into(),
                    ));
                }
                thread::yield_now();
            }
        }
        Ok(())
    }
}

struct JournalEvidence {
    pending_writes: u64,
    terminal_applied: bool,
    terminal_before: Option<ProjectRevision>,
    terminal_after: Option<ProjectRevision>,
    live_applied: bool,
    single_undo_step: bool,
}

struct WriteMergeOutcome {
    callback_join: JoinHandle<CallbackObservations>,
    receipt_outcome: ResolveOutcome,
    receipt_before: ProjectRevision,
    receipt_after: ProjectRevision,
    session_revision_after: ProjectRevision,
    live_matches_theirs: bool,
    undo_restores_ours: bool,
    undo_revision: ProjectRevision,
    journal: JournalEvidence,
    graph_builds: u64,
    last_built_revision: ProjectRevision,
    activation_matches_published: bool,
    prefetch_pushed: usize,
    input_bindings: Vec<LiveInputBinding>,
}

fn set_track_name(project: &mut Project, track: TrackId, name: &str) {
    project.tracks.get_mut(&track).unwrap().name = name.into();
}

struct MergeFixture {
    ours: Project,
    theirs: Project,
    plan: PinnedPlan,
    intent: ResolveIntent,
}

/// Project setup runs before engine composition so the declared
/// [`SemanticInput`] can name the strip the clip will feed — the
/// engine attaches to the already-committed snapshot and rebuilds on
/// the next notification.
fn setup_session_project(app: &mut SynvelisApp, root: &Path) -> (TrackId, StripId) {
    let source = {
        let wav = root.join("a.wav");
        write_fixture(&wav, u16::try_from(CHANNELS).unwrap(), 48_000, TOTAL_FRAMES).unwrap();
        let session = app.workspace_mut().session_mut();
        let imported = import_local(
            session.controller_mut(),
            &ImportRequest {
                path: wav,
                staging_root: root.join("staging"),
                media_root: root.join("media"),
                resume: None,
            },
        )
        .unwrap();
        imported.commit.source_id
    };
    let (track, lane) = {
        let session = app.workspace_mut().session_mut();
        add_track_strip(session)
    };
    let strip = {
        let session = app.workspace_mut().session_mut();
        add_clip(session, lane, source, 0, TOTAL_FRAMES as u64, 0);
        track_strip_id(session.project(), track)
    };
    (track, strip)
}

fn pinned_merge_fixture(
    project: &Project,
    revision: ProjectRevision,
    track: TrackId,
) -> MergeFixture {
    let ours = project.clone();
    let mut base = ours.clone();
    set_track_name(&mut base, track, "lead");
    let mut theirs = ours.clone();
    set_track_name(&mut theirs, track, "remote lead");
    let plan = PinnedPlan::new(
        [&base, &ours, &theirs].map(capture),
        &[ComparisonDomain::Arrangement],
    );
    let mut intent = plan.intent(ConflictSelection::Theirs).unwrap();
    intent.expected_project_revision = revision;
    MergeFixture {
        ours,
        theirs,
        plan,
        intent,
    }
}

fn terminal_journal_evidence(journal: &mut PendingGate, journal_key: &str) -> JournalEvidence {
    let terminal = journal
        .load(journal_key)
        .unwrap()
        .expect("terminal journal record");
    let (terminal_applied, terminal_before, terminal_after, live_applied, single_undo_step) =
        match terminal.state {
            ApplyJournalState::Applied(applied) => (
                true,
                Some(applied.before_revision),
                Some(applied.after_revision),
                applied.effects.live_applied,
                applied.effects.single_undo_step,
            ),
            _ => (false, None, None, false, false),
        };
    JournalEvidence {
        pending_writes: journal.pending_writes,
        terminal_applied,
        terminal_before,
        terminal_after,
        live_applied,
        single_undo_step,
    }
}

/// The composed production boundary: non-RT control half plus the
/// RT callback half and the generation-scoped input bindings the
/// callback thread feeds.
struct ComposedInputBoundary {
    control: SessionRoutingControl,
    callback: SessionRoutingCallback,
    device_in: PortId,
    inputs: Vec<LiveInputBinding>,
    published: u64,
    prefetch_pushed: usize,
}

/// Composes the split production engine, declares the live input on
/// `strip`, rebuilds, and verifies the publish/prefetch evidence the
/// oracle depends on — all before the callback thread starts.
fn compose_input_boundary(
    app: &mut SynvelisApp,
    root: &Path,
    strip: StripId,
) -> ComposedInputBoundary {
    let split = compose_split_routing_engine(app, session_config(root.join("media")), Vec::new())
        .expect("split production composition");
    let control: SessionRoutingControl = split.control;
    let callback = split.callback;

    control.set_live_inputs(vec![SemanticInput { strip }]);
    app.workspace_mut().session_mut().notify_committed_change();

    assert!(control.graph_builds() >= 1);
    assert_eq!(
        control.last_built_revision(),
        app.workspace().session().revision()
    );
    assert!(control.last_prepare_error().is_none());
    let published = match control.receipt().expect("publish receipt").state {
        RoutingActivationState::Published { generation, .. } => generation,
        ref state => panic!("expected Published, got {state:?}"),
    };
    let device_in = control
        .device_input()
        .expect("published device input boundary");
    let inputs = control.input_bindings();
    assert_eq!(inputs.len(), 1, "one declared live input binds once");
    assert_eq!(inputs[0].strip, strip);
    let mut prefetch_pushed = 0_usize;
    for _ in 0..8 {
        prefetch_pushed += control.pump_prefetch();
    }
    assert!(
        prefetch_pushed >= TOTAL_BLOCKS,
        "prefetch did not stage the fixture: {prefetch_pushed}/{TOTAL_BLOCKS}"
    );
    ComposedInputBoundary {
        control,
        callback,
        device_in,
        inputs,
        published,
        prefetch_pushed,
    }
}

fn write_merge_worker(root: &Path) -> WriteMergeOutcome {
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".to_string()));
    let (track, strip) = setup_session_project(&mut app, root);
    let boundary = compose_input_boundary(&mut app, root, strip);
    let ComposedInputBoundary {
        control,
        callback,
        device_in,
        inputs,
        published,
        prefetch_pushed,
    } = boundary;

    let fixture = pinned_merge_fixture(
        app.workspace().session().project(),
        app.workspace().session().revision(),
        track,
    );

    let warm_done = Arc::new(AtomicBool::new(false));
    let pending_entered = Arc::new(AtomicBool::new(false));
    let measured_done = Arc::new(AtomicBool::new(false));
    let callback_join = {
        let warm_done = Arc::clone(&warm_done);
        let pending_entered = Arc::clone(&pending_entered);
        let measured_done = Arc::clone(&measured_done);
        thread::spawn(move || {
            callback_worker(
                callback,
                device_in,
                inputs,
                &warm_done,
                &pending_entered,
                &measured_done,
            )
        })
    };
    wait_flag(&warm_done, "callback warm-up");
    let activation_matches_published =
        match control.poll_activation().expect("activation receipt").state {
            RoutingActivationState::Active { generation, .. } => generation == published,
            ref state => panic!("expected Active, got {state:?}"),
        };
    assert!(activation_matches_published);

    let mut journal = PendingGate {
        inner: InMemoryApplyJournal::new(),
        pending_entered: Arc::clone(&pending_entered),
        measured_done: Arc::clone(&measured_done),
        pending_writes: 0,
    };
    let revision_before = app.workspace().session().revision();
    let receipt = app.workspace_mut().session_mut().apply_merge_resolution(
        &fixture.intent,
        &ResolveServices {
            plans: &fixture.plan,
            assets: None,
        },
        &mut journal,
        &SnapshotCancel::new(),
    );
    let session_revision_after = app.workspace().session().revision();
    let live_matches_theirs = app.workspace().session().project() == &fixture.theirs;
    let journal_key = receipt.journal_id.clone().expect("journal key");
    let journal = terminal_journal_evidence(&mut journal, &journal_key);
    let undo_applied = app.workspace_mut().session_mut().undo().unwrap();
    let undo_revision = app.workspace().session().revision();
    let undo_restores_ours = undo_applied && app.workspace().session().project() == &fixture.ours;

    WriteMergeOutcome {
        callback_join,
        receipt_outcome: receipt.outcome,
        receipt_before: revision_before,
        receipt_after: receipt.after_revision,
        session_revision_after,
        live_matches_theirs,
        undo_restores_ours,
        undo_revision,
        journal,
        graph_builds: control.graph_builds(),
        last_built_revision: control.last_built_revision(),
        activation_matches_published,
        prefetch_pushed,
        input_bindings: control.input_bindings(),
    }
}

#[test]
fn production_input_boundary_write_merge_and_callback_feed() {
    let root = scratch("integration");
    let writer = thread::spawn({
        let root = root.clone();
        move || write_merge_worker(&root)
    });
    let write = writer.join().expect("write/merge worker joins");
    let callback = write.callback_join.join().expect("callback worker joins");

    assert_eq!(write.receipt_outcome, ResolveOutcome::Applied);
    assert_eq!(write.session_revision_after.0, write.receipt_before.0 + 1);
    assert_eq!(write.receipt_after.0, write.receipt_before.0 + 1);
    assert!(write.live_matches_theirs);
    assert!(write.undo_restores_ours);
    assert_eq!(write.undo_revision.0, write.session_revision_after.0 + 1);
    assert_eq!(write.journal.pending_writes, 1);
    assert!(write.journal.terminal_applied);
    assert_eq!(write.journal.terminal_before, Some(write.receipt_before));
    assert_eq!(
        write.journal.terminal_after,
        Some(write.session_revision_after)
    );
    assert!(write.journal.live_applied);
    assert!(write.journal.single_undo_step);
    assert!(write.activation_matches_published);
    assert_eq!(write.last_built_revision, write.undo_revision);
    assert!(write.graph_builds >= 2);

    // The published plan carried exactly the declared input boundary —
    // `input_writer` succeeding on `out_port` inside the callback is
    // itself the `PreparedPlan::inputs` evidence (the runtime only
    // stamps ports the compiled plan filed as inputs).
    assert_eq!(write.input_bindings.len(), 1);

    assert_eq!(callback.total_blocks, TOTAL_BLOCKS);
    assert_eq!(callback.measured_blocks, MEASURED_BLOCKS);
    assert_eq!(callback.total_frames, TOTAL_FRAMES);
    assert_eq!(callback.allocation_delta.allocations, 0);
    assert_eq!(callback.allocation_delta.reallocations, 0);
    assert_eq!(callback.allocation_delta.deallocations, 0);
    assert_eq!(callback.allocation_delta.bytes_allocated, 0);
    assert_eq!(callback.allocation_delta.bytes_deallocated, 0);
    assert_eq!(callback.allocation_delta.bytes_reallocated, 0);
    for (channel, samples) in callback.pcm.iter().enumerate() {
        for (frame, &actual) in samples.iter().enumerate() {
            // Clip playback and the live input sum at the strip
            // fan-in, then pass unity faders bit-exact to the sink.
            let expected = fixture_sample_f32(channel, frame) + input_sample_f32(channel, frame);
            assert_eq!(
                actual, expected,
                "PCM mismatch channel={channel} frame={frame}"
            );
        }
    }

    println!(
        "VCSW-FAULT-06-INPUT-BOUNDARY composition=compose_split_routing_engine session=same-project-session rt_owner=SessionRoutingCallback driver=RoutingInputDriver write_worker=joined callback_worker=joined journal_pending={} journal=Applied callback_blocks={} measured_pending_blocks={} frames={} alloc_delta={{allocations:{},reallocations:{},deallocations:{},bytes_allocated:{},bytes_deallocated:{},bytes_reallocated:{}}} pcm=clip+input-sum-oracle inputs={} activation=Active revision={}->{} undo_revision={} live=theirs undo=ours prefetch_pushed={}",
        write.journal.pending_writes,
        callback.total_blocks,
        callback.measured_blocks,
        callback.total_frames,
        callback.allocation_delta.allocations,
        callback.allocation_delta.reallocations,
        callback.allocation_delta.deallocations,
        callback.allocation_delta.bytes_allocated,
        callback.allocation_delta.bytes_deallocated,
        callback.allocation_delta.bytes_reallocated,
        write.input_bindings.len(),
        write.receipt_before.0,
        write.session_revision_after.0,
        write.undo_revision.0,
        write.prefetch_pushed,
    );
}

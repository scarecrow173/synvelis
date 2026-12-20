//! VCS-W06 S4 production-headless RT integration acceptance.
//!
//! The same production `ProjectSession` owns the write/merge operation and
//! the split routing control half. Only `SessionRoutingCallback` moves to
//! the independent callback thread. The PCM oracle is the deterministic
//! fixture sample law, not engine-internal evidence.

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
    SessionEngineConfig, SessionRoutingControl, SynvelisApp, compose_split_routing_engine,
};
use synvelis_player::PortId;
use synvelis_player::fixture::{fixture_sample_f32, write_fixture};
use synvelis_player::import::{ImportRequest, import_local};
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
    SnapshotCancel, SnapshotResolver, SourceFrame, SourceId, SourceRange, TimeAnchor, TrackId,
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
            approval_ticket: "w06-merge-approval".into(),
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
        "synvelis-vcsw06-prod-headless-{}-{}-{}",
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

fn wait_flag(flag: &AtomicBool, label: &str) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !flag.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline, "timed out waiting for {label}");
        thread::yield_now();
    }
}

fn process_captured_block(
    callback: &mut synvelis_app::SessionRoutingCallback,
    device_in: PortId,
    pcm: &mut [Vec<f32>],
    block: usize,
) {
    callback.process(BLOCK_FRAMES).expect("callback process");
    let output = callback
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
    mut callback: synvelis_app::SessionRoutingCallback,
    device_in: PortId,
    warm_done: &AtomicBool,
    pending_entered: &AtomicBool,
    measured_done: &AtomicBool,
) -> CallbackObservations {
    let mut pcm = vec![vec![0.0_f32; TOTAL_FRAMES]; CHANNELS];
    for block in 0..WARM_BLOCKS {
        process_captured_block(&mut callback, device_in, &mut pcm, block);
    }
    warm_done.store(true, Ordering::Release);
    wait_flag(pending_entered, "merge journal Pending");

    let allocation_start = INSTRUMENTED_SYSTEM.stats();
    for block in WARM_BLOCKS..TOTAL_BLOCKS {
        process_captured_block(&mut callback, device_in, &mut pcm, block);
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

fn setup_session_project(app: &mut SynvelisApp, root: &Path) -> TrackId {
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
        session.notify_committed_change();
        imported.commit.source_id
    };
    let (track, lane) = {
        let session = app.workspace_mut().session_mut();
        add_track_strip(session)
    };
    let session = app.workspace_mut().session_mut();
    add_clip(session, lane, source, 0, TOTAL_FRAMES as u64, 0);
    track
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

fn write_merge_worker(root: &Path) -> WriteMergeOutcome {
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".to_string()));
    let split =
        compose_split_routing_engine(&mut app, session_config(root.join("media")), Vec::new())
            .expect("split production composition");
    let control: SessionRoutingControl = split.control;
    let callback = split.callback;

    let track = setup_session_project(&mut app, root);

    assert!(control.graph_builds() >= 5);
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
    let mut prefetch_pushed = 0_usize;
    for _ in 0..8 {
        prefetch_pushed += control.pump_prefetch();
    }
    assert!(
        prefetch_pushed >= TOTAL_BLOCKS,
        "prefetch did not stage the fixture: {prefetch_pushed}/{TOTAL_BLOCKS}"
    );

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
    }
}

#[test]
fn production_headless_write_merge_and_callback_split_integration() {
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
    assert!(write.graph_builds >= 6);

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
            assert_eq!(
                actual,
                fixture_sample_f32(channel, frame),
                "PCM mismatch channel={channel} frame={frame}"
            );
        }
    }

    println!(
        "VCSW-FAULT-06-PROD-HEADLESS composition=compose_split_routing_engine session=same-project-session rt_owner=SessionRoutingCallback write_worker=joined callback_worker=joined journal_pending={} journal=Applied callback_blocks={} measured_pending_blocks={} frames={} alloc_delta={{allocations:{},reallocations:{},deallocations:{},bytes_allocated:{},bytes_deallocated:{},bytes_reallocated:{}}} pcm=fixture-sample-oracle activation=Active revision={}->{} undo_revision={} live=theirs undo=ours prefetch_pushed={}",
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
        write.receipt_before.0,
        write.session_revision_after.0,
        write.undo_revision.0,
        write.prefetch_pushed,
    );
}

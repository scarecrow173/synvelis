//! CB-E2E-01: actual ordinary `AudioClip` and `TakeUsage` branch PCM lifecycle.
use super::pcm_fixture::{Scratch, add_clip, add_track, register_audio, verify_graph_wav};
use super::*;
use std::fs;

use synvelis_player::fixture::{fixture_sample_f32, wav_pcm16};
use synvelis_project::{
    ClipId, CompCandidateRef, CompOp, CompRegionId, CounterIdGenerator, LaneId, MusicalRange,
    Project, ProjectController, ProjectRange, RenderBranchTarget, SessionFrame, SessionRange,
    SourceId, SourceState, TakeGroupId, TakeId, resolve_render_project,
    variant::{
        BranchEditOp, BranchEditOpIntent, DomainAdapter, TakeUsageAdapter, TakeUsageTarget,
        edit_branch_op,
    },
};

use synvelis_recording::{RecordingOp, SynvelisOp};

const END: usize = 150;
const LIVE_FRAMES: usize = 192;
const RATE: u32 = 48_000;

// Each tuple is (timeline first frame, length, absolute source first frame).
// The expected output is independent of playback plans and branch render
// results. Fixed default 120 BPM/PPQN960 means 25 frames/tick, and the
// common fixture sets each track's fader to exactly 0.5.
type Window = (usize, usize, usize);

fn oracle(windows: &[Window]) -> Vec<Vec<f32>> {
    (0..2)
        .map(|ch| {
            (0..LIVE_FRAMES)
                .map(|frame| {
                    windows.iter().fold(0.0_f32, |mix, &(start, len, source)| {
                        if (start..start + len).contains(&frame) {
                            mix + 0.5 * fixture_sample_f32(ch, source + frame - start)
                        } else {
                            mix
                        }
                    })
                })
                .collect()
        })
        .collect()
}

struct Case {
    root: Scratch,
    bundle: PathBuf,
    app: SynvelisApp,
    source: SourceId,
    original: PathBuf,
    bytes: Vec<u8>,
}

impl Case {
    fn new(name: &str) -> Self {
        let root = Scratch(bundle_dir(name));
        let bundle = root.0.join("project");
        let mut app = SynvelisApp::new_with_local_bundle_imports(BackendReport::available(
            "test",
            "headless".into(),
        ));
        app.project_new(bundle.to_str().unwrap(), Some(name))
            .unwrap();
        let tempo = &app.workspace().session().project().tempo_map;
        assert_eq!(tempo.ppqn, 960);
        assert_eq!(tempo.tempo_events.len(), 1);
        assert_eq!(tempo.tempo_events[0].tick, 0);
        assert_eq!(tempo.tempo_events[0].bpm_milli, 120_000);
        let bytes = wav_pcm16(2, RATE, 512);
        let (source, original) = register_audio(&mut app, &bundle.join("media"), &bytes);
        apply_op(
            &mut app,
            ProjectOp::SetSourceState {
                source_id: source,
                state: SourceState::Committed,
            },
        );
        Self {
            root,
            bundle,
            app,
            source,
            original,
            bytes,
        }
    }
}

fn raw_eq(project: &Project, original: &Project, untouched: &[ClipId]) {
    assert_eq!(project.assets, original.assets);
    assert_eq!(project.sources, original.sources);
    assert_eq!(project.recording, original.recording);
    for id in untouched {
        assert_eq!(project.clips[id], original.clips[id]);
    }
}

fn verify(
    controller: &ProjectController,
    root: &Path,
    media: &Path,
    file: &str,
    windows: &[Window],
) {
    verify_graph_wav(
        controller,
        media,
        root.join(file),
        END,
        oracle(windows),
        windows.len(),
    );
}

fn verify_branch(
    fixture: &DiffFixture,
    root: &Path,
    branch: BranchId,
    file: &str,
    windows: &[Window],
) -> Project {
    let live = fixture.app.workspace().session();
    let store = DirectoryBranchContentStore::new(fixture.bundle.join("branch-content"));
    let projected = resolve_render_project(
        live.project(),
        Some(RenderBranchTarget {
            variant_set: fixture.variant_set,
            branch,
            store: &store,
        }),
    )
    .unwrap();
    let controller = ProjectController::new_at_revision(
        projected.project,
        live.revision(),
        Box::new(CounterIdGenerator::new(1)),
    );
    verify(
        &controller,
        root,
        &fixture.bundle.join("media"),
        file,
        windows,
    );
    controller.live().clone()
}

// Both existing adapters use exactly this public Fork/Edit/Compare/Adopt
// path. Compare is the semantic App operation; independent real branch
// projections supply the audible A/B oracle, not a fabricated Signal
// provider, artifact-store test or GUI/device measurement.
#[allow(clippy::too_many_lines)] // One explicit branched audio lifecycle.
fn run_case(
    case: Case,
    adapter: &dyn DomainAdapter,
    scope: VariantScope,
    edits: &[BranchEditOp],
    untouched: &[ClipId],
    plain: &[Window],
    candidate: &[Window],
) {
    let Case {
        root,
        bundle,
        mut app,
        original,
        bytes,
        ..
    } = case;
    let media = bundle.join("media");
    let authored = app.workspace().session().project().clone();
    let controller = app.workspace_mut().session_mut().controller_mut();
    let mut store = DirectoryBranchContentStore::new(bundle.join("branch-content"));
    let fork = fork_variant_set(
        controller,
        adapter,
        &mut store,
        &SnapshotResolver::new(),
        scope,
        &SnapshotCancel::new(),
    )
    .unwrap();
    for op in edits {
        let revision = controller.live().variant_sets[&fork.variant_set].branches[&fork.candidate]
            .content
            .revision();
        edit_branch_op(
            controller,
            adapter,
            &mut store,
            &BranchEditOpIntent {
                variant_set: fork.variant_set,
                branch: fork.candidate,
                expected_branch_revision: revision,
                op: op.clone(),
            },
        )
        .unwrap();
    }
    assert_eq!(controller.live().clips, authored.clips);
    assert_eq!(controller.live().comp, authored.comp);
    raw_eq(controller.live(), &authored, untouched);
    let mut f = DiffFixture {
        app,
        bundle,
        variant_set: fork.variant_set,
        adopted: fork.adopted,
        candidate: fork.candidate,
    };
    let view = f.open_view();
    let left = f.pin(f.adopted);
    let right = f.pin(f.candidate);
    let before = f.app.workspace().session().project().clone();
    let revision = f.app.workspace().session().revision();
    let history = f
        .app
        .workspace()
        .session()
        .controller()
        .history_states()
        .count();
    let compared = f
        .action(&view, json!({"action":"compare","left":left,"right":right}))
        .unwrap();
    assert_eq!(compared["ok"], json!(true));
    let target = f.view(&view).unwrap()["state"]["target"].clone();
    assert_eq!(target["left"]["branch"], json!(fork.adopted));
    assert_eq!(target["right"]["branch"], json!(fork.candidate));
    let session = f.app.workspace().session();
    assert_eq!(session.revision(), revision);
    assert_eq!(session.project(), &before);
    assert_eq!(session.controller().history_states().count(), history);

    let a = verify_branch(&f, &root.0, fork.adopted, "branch-a.wav", plain);
    let b = verify_branch(&f, &root.0, fork.candidate, "branch-b.wav", candidate);
    raw_eq(&a, &authored, untouched);
    raw_eq(&b, &authored, untouched);
    assert_ne!(
        fs::read(root.0.join("branch-a.wav")).unwrap(),
        fs::read(root.0.join("branch-b.wav")).unwrap()
    );
    let session = f.app.workspace().session();
    assert_eq!(session.project(), &before);
    assert_eq!(session.revision(), revision);
    verify(session.controller(), &root.0, &media, "before.wav", plain);
    assert_eq!(fs::read(&original).unwrap(), bytes);

    let adopted = f
        .action(
            &view,
            json!({
                "action": "adopt",
                "approval": "cb11-explicit-audio-adopt",
                "branch": serde_json::to_value(right.branch).unwrap(),
                "revision": right.revision.0,
            }),
        )
        .unwrap();
    assert_eq!(adopted["ok"], json!(true));
    let session = f.app.workspace().session();
    let after = session.project().clone();
    assert_eq!(session.revision().0, revision.0 + 1);
    assert_eq!(
        after.variant_sets[&fork.variant_set].adopted,
        fork.candidate
    );
    assert_eq!(after.clips, b.clips);
    assert_eq!(after.comp, b.comp);
    raw_eq(&after, &authored, untouched);
    verify(
        session.controller(),
        &root.0,
        &media,
        "adopted.wav",
        candidate,
    );
    assert_eq!(fs::read(&original).unwrap(), bytes);

    let session = f.app.workspace_mut().session_mut();
    assert!(session.undo().unwrap());
    assert_eq!(session.project(), &before);
    raw_eq(session.project(), &authored, untouched);
    verify(session.controller(), &root.0, &media, "undo.wav", plain);
    assert!(session.redo().unwrap());
    assert_eq!(session.project(), &after);
    raw_eq(session.project(), &authored, untouched);
    verify(session.controller(), &root.0, &media, "redo.wav", candidate);
    f.app.project_save().unwrap();
    f.app.project_reload().unwrap();
    let reopened = f.app.workspace().session();
    assert_eq!(
        reopened.project().variant_sets[&fork.variant_set].adopted,
        fork.candidate
    );
    assert_eq!(reopened.project().clips, after.clips);
    assert_eq!(reopened.project().comp, after.comp);
    raw_eq(reopened.project(), &authored, untouched);
    verify(
        reopened.controller(),
        &root.0,
        &media,
        "reopened.wav",
        candidate,
    );
    assert_eq!(fs::read(original).unwrap(), bytes);
}

#[test]
fn audio_clip_branch_trim_move_actual_pcm_adopt_undo_and_reopen() {
    let mut case = Case::new("audio-clip-branch-pcm");
    let (_, lane) = add_track(&mut case.app, "selected clip");
    let (_, foreign_lane) = add_track(&mut case.app, "foreign clip");
    let clip = add_clip(&mut case.app, lane, case.source, 0, 0);
    let foreign = add_clip(&mut case.app, foreign_lane, case.source, 1, 200);
    let edits = [
        BranchEditOp::Project(ProjectOp::SetClipExtent {
            clip_id: clip,
            extent: ClipExtent::Musical(MusicalDuration::new(1).unwrap()),
        }),
        BranchEditOp::Project(ProjectOp::SetClipPlayback {
            clip_id: clip,
            playback: ClipPlayback {
                mapping: PlaybackMapping::Natural,
                source_region: SourceRange::try_new(
                    SourceFrame::new(80).unwrap(),
                    SourceFrame::new(105).unwrap(),
                )
                .unwrap(),
            },
        }),
        BranchEditOp::Project(ProjectOp::MoveClip {
            clip_id: clip,
            anchor: TimeAnchor::Musical(MusicalTick::new(4)),
        }),
    ];
    run_case(
        case,
        &AudioClipAdapter::new(),
        VariantScope::AudioClip { clip },
        &edits,
        &[foreign],
        &[(0, 50, 0), (25, 50, 200)],
        &[(100, 25, 80), (25, 50, 200)],
    );
}

fn apply_synvelis(app: &mut SynvelisApp, op: SynvelisOp) {
    let session = app.workspace_mut().session_mut();
    session.apply(op, session.revision()).unwrap();
}

fn recording(app: &mut SynvelisApp, op: RecordingOp) {
    apply_synvelis(app, SynvelisOp::Recording(op));
}

fn comp(app: &mut SynvelisApp, op: CompOp) {
    apply_synvelis(app, SynvelisOp::Comp(op));
}

fn mr(start: i64, end: i64) -> ProjectRange {
    ProjectRange::Musical(
        MusicalRange::try_new(MusicalTick::new(start), MusicalTick::new(end)).unwrap(),
    )
}

fn live(app: &SynvelisApp) -> &Project {
    app.workspace().session().project()
}

/// Two actual-source takes, each on its own registered recording pass.
/// Fixture capture metadata is authored through normal `RecordingOp`s;
/// no claim is made about a physical ADC or native capture session.
fn create_takes(app: &mut SynvelisApp, lane: LaneId, source_id: SourceId) -> [TakeId; 2] {
    apply_op(
        app,
        ProjectOp::RegisterClockEpoch {
            description: "branch PCM".into(),
        },
    );
    let epoch = *live(app).clock_epochs.keys().next_back().unwrap();
    recording(
        app,
        RecordingOp::CreateSession {
            name: "two captured takes".into(),
        },
    );
    let session_id = *live(app).recording.sessions.keys().next_back().unwrap();
    recording(app, RecordingOp::OpenSession { session_id });
    recording(
        app,
        RecordingOp::RegisterStream {
            session_id,
            lane_id: lane,
            clock_epoch_id: epoch,
        },
    );
    let stream_id = *live(app).recording.streams.keys().next_back().unwrap();
    let mut takes = Vec::new();
    for index in 0..2_u32 {
        let lo = i64::from(index) * 128;
        let hi = lo + 128;
        recording(app, RecordingOp::RegisterPass { session_id, index });
        let pass_id = *live(app).recording.passes.keys().next_back().unwrap();
        recording(
            app,
            RecordingOp::RegisterSegment {
                stream_id,
                pass_id,
                session_range: SessionRange::try_new(
                    SessionFrame::new(lo).unwrap(),
                    SessionFrame::new(hi).unwrap(),
                )
                .unwrap(),
                source_range: SourceRange::try_new(
                    SourceFrame::new(lo).unwrap(),
                    SourceFrame::new(hi).unwrap(),
                )
                .unwrap(),
                source_id,
            },
        );
        let segment = *live(app).recording.segments.keys().next_back().unwrap();
        recording(
            app,
            RecordingOp::RegisterTake {
                session_id,
                pass_id,
                stream_id,
                lane_id: lane,
                source_id,
                segment_ids: vec![segment],
            },
        );
        let take_id = *live(app).recording.takes.keys().next_back().unwrap();
        recording(app, RecordingOp::MarkTakeVerified { take_id });
        takes.push(take_id);
    }
    recording(app, RecordingOp::CloseSession { session_id });
    recording(app, RecordingOp::FinalizeSession { session_id });
    takes.try_into().unwrap()
}

fn take(take_id: TakeId, offset: i64) -> CompCandidateRef {
    CompCandidateRef::Take {
        take_id,
        source_offset: SourceFrame::new(offset).unwrap(),
    }
}

fn create_comp(
    app: &mut SynvelisApp,
    lane: LaneId,
    takes: [TakeId; 2],
) -> (TakeGroupId, [CompRegionId; 2]) {
    comp(
        app,
        CompOp::RegisterTakeGroup {
            lane_id: lane,
            target_range: mr(0, 4),
            take_ids: takes.to_vec(),
            source_rate: RATE,
        },
    );
    let group = *live(app).comp.take_groups.keys().next_back().unwrap();
    comp(
        app,
        CompOp::CreateComp {
            take_group_id: group,
        },
    );
    let comp_id = *live(app).comp.comps.keys().next_back().unwrap();
    for (range, source_offset) in [(mr(0, 2), 8), (mr(2, 4), 72)] {
        comp(
            app,
            CompOp::AddCompRegion {
                comp_id,
                project_range: range,
                candidate: take(takes[0], source_offset),
                mapping: PlaybackMapping::Natural,
            },
        );
    }
    comp(
        app,
        CompOp::SetActiveComp {
            take_group_id: group,
            comp_id: Some(comp_id),
        },
    );
    (
        group,
        live(app).comp.comps[&comp_id]
            .region_ids
            .clone()
            .try_into()
            .unwrap(),
    )
}

#[test]
fn take_usage_branch_reselect_trim_actual_pcm_preserves_raw_takes() {
    let mut case = Case::new("take-usage-branch-pcm");
    let (_, lane) = add_track(&mut case.app, "selected comp");
    let (_, foreign_lane) = add_track(&mut case.app, "foreign clip");
    // Ordinary authored raw lane clip is superseded by the active comp,
    // even during the candidate's shortened region; it must never mix in.
    let raw_clip = add_clip(&mut case.app, lane, case.source, 0, 350);
    let foreign = add_clip(&mut case.app, foreign_lane, case.source, 1, 280);
    let takes = create_takes(&mut case.app, lane, case.source);
    let (group, [first, second]) = create_comp(&mut case.app, lane, takes);
    let edits = [
        BranchEditOp::Comp(CompOp::SetCompRegionCandidate {
            region_id: first,
            candidate: take(takes[1], 160),
        }),
        BranchEditOp::Comp(CompOp::SetCompRegionRange {
            region_id: second,
            project_range: mr(2, 3),
        }),
    ];
    run_case(
        case,
        &TakeUsageAdapter::new(),
        VariantScope::TakeUsage {
            target: TakeUsageTarget { take_group: group },
        },
        &edits,
        &[raw_clip, foreign],
        &[(0, 50, 8), (50, 50, 72), (25, 50, 280)],
        &[(0, 50, 160), (50, 25, 72), (25, 50, 280)],
    );
}

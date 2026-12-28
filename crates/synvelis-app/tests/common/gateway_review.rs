//! Saved MIDI project and real gateway shared by the writer and window tests.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use ruviform_ui::BackendReport;
use serde_json::{Value, json};
use synvelis_app::SynvelisApp;
use synvelis_gateway::*;
use synvelis_project::controller::ProjectBaselineIdentity;
use synvelis_project::placement::{
    ClipExtent, ClipPlacement, ClipPlayback, PlaybackMapping, TimeAnchor,
};
use synvelis_project::range::SourceRange;
use synvelis_project::{
    DirectoryBundleStore, MidiDivision, MusicalDuration, MusicalTick, ProjectOp, ProjectStore,
    SnapshotEnvelope, SourceFrame, SourceId,
};
use synvelis_project::{MidiNote, MidiTick, NoteId, Project, ProjectRevision, SavedState};
use synvelis_workspace::{GatewayUi, GatewayUiDeps, ProjectSession};

const PREPARE: &str = "synvelis.operation.prepare";
const ADD_NOTE: &str = "synvelis.midi.note.add";
pub(super) const TASK: &str = "task-note";
pub(super) const GRANT: &str = "grant-note";

pub(super) fn capability(id: &str) -> CapabilityRef {
    CapabilityRef {
        id: CapabilityId::new(id).unwrap(),
        version: CapabilityVersion::new(1, 0),
    }
}

pub(super) fn edit(session: &mut ProjectSession, op: ProjectOp) {
    session.apply(op, session.revision()).unwrap();
}

// Two linked clips and an unrelated MIDI source. Reopen after setup so
// every undo entry observed by the test was created during the review.
pub(super) fn open_project(bundle: &Path, backend: BackendReport) -> (SynvelisApp, SourceId) {
    let mut app = SynvelisApp::new(backend);
    app.project_new(bundle.to_str().unwrap(), Some("Review"))
        .unwrap();
    let session = app.workspace_mut().session_mut();
    for division in [960, 480] {
        edit(
            session,
            ProjectOp::AddMidiSource {
                division: MidiDivision::ppqn(division).unwrap(),
            },
        );
    }
    let source = *session.project().midi_sources.keys().next().unwrap();
    edit(
        session,
        ProjectOp::AddTrack {
            name: "Piano".into(),
        },
    );
    let track_id = *session.project().tracks.keys().next().unwrap();
    edit(session, ProjectOp::AddLane { track_id });
    let lane_id = *session.project().lanes.keys().next().unwrap();
    for start in [0, 1920] {
        edit(
            session,
            ProjectOp::AddClip {
                lane_id,
                source_id: source,
                placement: ClipPlacement {
                    anchor: TimeAnchor::Musical(MusicalTick::new(start)),
                    extent: ClipExtent::Musical(MusicalDuration::new(1920).unwrap()),
                },
                playback: ClipPlayback {
                    source_region: SourceRange::try_new(
                        SourceFrame::ZERO,
                        SourceFrame::new(1920).unwrap(),
                    )
                    .unwrap(),
                    mapping: PlaybackMapping::Natural,
                },
            },
        );
    }
    app.project_save().unwrap();
    app.project_reload().unwrap();
    (app, source)
}

pub(super) fn grant(
    session: &ProjectSession,
    source: SourceId,
    agent: &CallerIdentity,
    issuer: &Principal,
) -> Grant {
    let target = ResourceRef::Source(source);
    let resources = session
        .project()
        .clips
        .values()
        .filter(|clip| clip.source_id == source)
        .map(|clip| ResourceRef::Clip(clip.id))
        .chain([target])
        .collect();
    Grant {
        id: GrantRef::new(GRANT).unwrap(),
        issued_by: issuer.clone(),
        principal: agent.principal().clone(),
        project: session.project().project_id,
        binding: GrantBinding::Task {
            task: TaskRef::new(TASK).unwrap(),
        },
        capabilities: [PREPARE, ADD_NOTE, APPLY_ID].map(capability).into(),
        permissions: PermissionSet::of([
            PermissionKind::MutateProject,
            PermissionKind::ReadContext,
        ]),
        data_access: DataAccessSet::of([
            DataAccessClass::MetadataRead,
            DataAccessClass::StructuredContentRead,
            DataAccessClass::ExternalDisclosure,
        ]),
        scope: ResourceScope::Exact { resources },
        create_within: Some(CreateWithin {
            parents: OwnerConstraint::OneOf {
                refs: BTreeSet::from([target]),
            },
            kinds: BTreeSet::from([ResourceKind::Note]),
            placement: None,
        }),
        approval_policy: ApprovalPolicy::ApproveToApply,
        limits: GrantLimits::default(),
        validity: Validity {
            expires_at: Some(PolicyInstant::new(2_000)),
            revoked: false,
        },
        epoch_ceiling: None,
        issued_at_revision: Some(session.revision()),
    }
}

fn request(session: &ProjectSession, capability: &str, args: &Value) -> Value {
    json!({
        "request_id": format!("review-{capability}"),
        "capability": {"id": capability, "version": {"major": 1, "minor": 0}},
        "schema": {"name": format!("{capability}.input"), "version": {"major": 1, "minor": 0}},
        "project": session.project().project_id.to_tagged(),
        "task": TASK,
        "grant": GRANT,
        "args": args,
        "consistency": {"kind": "expected-revision", "revision": session.revision().0},
    })
}

pub(super) fn review_gateway(
    session: &ProjectSession,
    root: &Path,
    clock: &Arc<ManualClock>,
    caller: CallerIdentity,
    snapshots: Arc<MemorySnapshotSource>,
) -> (
    GatewayUi,
    Arc<CommitGate<MutexFence, ProjectBaselineIdentity>>,
) {
    let policy = Arc::new(InMemoryPolicyStore::new());

    // Preparation reads the saved snapshot. The gate only borrows the
    // actual owner at commit, including if Live has since advanced.
    let disk = DirectoryBundleStore::open_existing(root.join("project")).unwrap();
    let bytes = disk.read_snapshot(&disk.head().unwrap().unwrap()).unwrap();
    let base: SnapshotEnvelope = serde_json::from_slice(&bytes).unwrap();
    snapshots.commit(base.project_id, base.revision, base.project);
    let oracle = Arc::new(ProjectOracle::new(
        snapshots.pin(base.project_id, base.revision).unwrap(),
    ));
    let evaluator = || GrantPolicy::new(policy.clone(), clock.clone(), oracle.clone());
    let context = Arc::new(ContextProjectionEngine::new(
        snapshots.clone(),
        Arc::new(NoSelectionSource),
        Arc::new(evaluator()),
        clock.clone(),
        ContextBudget::default(),
    ));
    let proposals = Arc::new(ProposalStore::new(clock.clone(), 60_000, 30_000, 8));
    let prepare_policy = Arc::new(PreparePolicy::new(policy.clone(), clock.clone()));
    let prepare = Arc::new(PrepareEngine::new(
        context,
        prepare_policy.clone(),
        PrepareBudget::default(),
        proposals.clone(),
    ));
    let proposal_engine = Arc::new(ProposalEngine::new(
        proposals.clone(),
        snapshots,
        policy.clone(),
        prepare_policy,
    ));
    let mut gateway = Gateway::with_evaluator(Box::new(ProposalGate::new(
        proposals.clone(),
        Box::new(evaluator()),
    )));
    prepare.install(&mut gateway).unwrap();
    proposal_engine.install(&mut gateway).unwrap();

    let deps = GateDeps {
        policy: policy.clone(),
        admin: policy.clone(),
        evaluator: evaluator(),
        proposals: proposals.clone(),
        apply_capability: gateway
            .registry()
            .describe(&capability(APPLY_ID))
            .unwrap()
            .clone(),
        variant: None,
        render: None,
    };
    let (journal, _) = FileJournal::open(root.join("commit.journal")).unwrap();
    let gate = Arc::new(
        CommitGate::for_session(session.controller(), journal, deps, MutexFence::new()).unwrap(),
    );
    let ui = GatewayUi::new(
        caller,
        gateway,
        GatewayUiDeps {
            policy,
            admin: Arc::new(NoAdminPort),
            permits: Box::new(MemoryPermitStore::new()),
            proposals,
            proposal_engine,
            committer: gate.clone(),
            jobs: None,
            clock: clock.clone(),
        },
    );
    (ui, gate)
}

pub(super) fn prepare_note(
    session: &ProjectSession,
    ui: &mut GatewayUi,
    agent: &CallerIdentity,
    source: SourceId,
    key: u8,
) -> (u64, Value) {
    prepare_operation(
        session,
        ui,
        agent,
        &json!({
            "capability": capability(ADD_NOTE),
            "target": {"shape": "resource", "kind": "source", "id": source.to_tagged()},
            "args": {"key": key, "velocity": 90, "range": {"domain": "source-native", "start": 720, "len": 240}},
        }),
    )
}

pub(super) fn prepare_operation(
    session: &ProjectSession,
    ui: &mut GatewayUi,
    agent: &CallerIdentity,
    operation: &Value,
) -> (u64, Value) {
    let prepare = request(session, PREPARE, &json!({"operation": operation}));
    let GatewayOutcome::Completed { result } =
        ui.gateway_mut().handle(&prepare, agent.clone()).unwrap()
    else {
        panic!("expected a prepared proposal");
    };
    let proposal = ProposalRef::new(result["proposal"].as_str().unwrap()).unwrap();
    let digest = result["digest"].as_str().unwrap();
    let surface = ui.open_approval(&proposal, digest).unwrap();
    let apply = request(
        session,
        APPLY_ID,
        &json!({"proposal": proposal.as_str(), "digest": digest}),
    );
    ui.note_proposal(proposal);
    (surface, apply)
}

#[derive(Debug, PartialEq)]
pub(super) struct Observed {
    pub(super) project: Project,
    pub(super) revision: ProjectRevision,
    pub(super) history: Vec<Project>,
    pub(super) can_undo: bool,
    pub(super) can_redo: bool,
    pub(super) saved: SavedState,
    pub(super) head: Vec<u8>,
    pub(super) builds: u64,
    pub(super) commits: Vec<(u64, CommitRecord)>,
}

pub(super) fn commits(root: &Path) -> Vec<(u64, CommitRecord)> {
    let bytes = fs::read(root.join("commit.journal")).unwrap();
    let replay = journal::replay(&bytes);
    assert_eq!(replay.stop, StopReason::CleanEnd);
    replay
        .records
        .into_iter()
        .filter_map(
            |record| match serde_json::from_slice(&record.payload).unwrap() {
                JournalPayload::Committed(commit) => Some((record.seq, *commit)),
                _ => None,
            },
        )
        .collect()
}

pub(super) fn observe(session: &ProjectSession, root: &Path) -> Observed {
    let controller = session.controller();
    Observed {
        project: session.project().clone(),
        revision: session.revision(),
        history: controller.history_states().cloned().collect(),
        can_undo: controller.undo_candidate().is_some(),
        can_redo: controller.redo_candidate().is_some(),
        saved: controller.saved().unwrap().clone(),
        head: fs::read(root.join("project/HEAD")).unwrap(),
        builds: session.engine().graph_builds(),
        commits: commits(root),
    }
}

pub(super) fn expected_project(before: &Project, source: SourceId) -> Project {
    let mut expected = before.clone();
    let id = NoteId::new(before.id_watermark);
    expected.id_watermark += 1;
    let notes = &mut expected.midi_sources.get_mut(&source).unwrap().notes;
    assert!(notes.is_empty());
    notes.insert(
        id,
        MidiNote {
            id,
            key: 67,
            velocity: 90,
            start: MidiTick::new(720).unwrap(),
            len: MidiTick::new(240).unwrap(),
        },
    );
    expected
}

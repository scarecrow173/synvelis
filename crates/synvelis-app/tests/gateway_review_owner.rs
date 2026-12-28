//! Headless writer contract. The GW-09 test adapter stays `TestFixture`.
//! Native delivery and local confirmation require separate evidence.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use ruviform_ui::BackendReport;
use serde_json::{Value, json};
use synvelis_app::{AppService, SynvelisApp};
use synvelis_gateway::fixture::FixtureAdapter;
use synvelis_gateway::*;
use synvelis_project::controller::ProjectBaselineIdentity;
use synvelis_project::placement::{
    ClipExtent, ClipPlacement, ClipPlayback, PlaybackMapping, TimeAnchor,
};
use synvelis_project::range::SourceRange;
use synvelis_project::{
    DirectoryBundleStore, MidiDivision, MidiNote, MidiTick, MusicalDuration, MusicalTick, NoteId,
    Project, ProjectOp, ProjectRevision, ProjectStore, SavedState, SnapshotEnvelope, SourceFrame,
    SourceId,
};
use synvelis_workspace::{
    CommitVerdict, EngineApplyState, GatewayUi, GatewayUiDeps, ProjectSession, SurfaceDecision,
};

const PREPARE: &str = "synvelis.operation.prepare";
const ADD_NOTE: &str = "synvelis.midi.note.add";
const TASK: &str = "task-note";
const GRANT: &str = "grant-note";

fn capability(id: &str) -> CapabilityRef {
    CapabilityRef {
        id: CapabilityId::new(id).unwrap(),
        version: CapabilityVersion::new(1, 0),
    }
}

fn edit(session: &mut ProjectSession, op: ProjectOp) {
    session.apply(op, session.revision()).unwrap();
}

// Two linked clips and an unrelated MIDI source. Reopen after setup so
// every undo entry observed by the test was created during the review.
fn open_project(bundle: &Path) -> (AppService, SourceId) {
    let mut app = SynvelisApp::new(BackendReport::available("test", "headless".into()));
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
    (AppService::new(app), source)
}

fn grant(
    session: &ProjectSession,
    source: SourceId,
    agent: &CallerIdentity,
    human: &CallerIdentity,
) -> Grant {
    let target = ResourceRef::Source(source);
    let resources = session
        .project()
        .clips
        .keys()
        .copied()
        .map(ResourceRef::Clip)
        .chain([target])
        .collect();
    Grant {
        id: GrantRef::new(GRANT).unwrap(),
        issued_by: human.principal().clone(),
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

struct Owner {
    service: AppService,
    gate: Arc<CommitGate<MutexFence, ProjectBaselineIdentity>>,
    ui: GatewayUi,
    clock: Arc<ManualClock>,
    agent: CallerIdentity,
    source: SourceId,
    surface: u64,
    apply: Value,
    root: tempfile::TempDir,
}

impl Owner {
    fn new() -> Self {
        Self::with_grant(|_| {})
    }

    fn with_grant(configure: impl FnOnce(&mut Grant)) -> Self {
        let root = tempfile::tempdir_in(synvelis_test_support::test_tmp_dir()).unwrap();
        let bundle = root.path().join("project");
        let (service, source) = open_project(&bundle);
        let session = service.app().workspace().session();
        let adapter = FixtureAdapter::for_testing();
        let agent = adapter.agent("note-agent").unwrap();
        let human = adapter.human("reviewer").unwrap();
        let clock = Arc::new(ManualClock::new(PolicyInstant::new(1_000)));
        let (mut ui, gate) = review_gateway(session, root.path(), &clock, human);
        gate.issue_task(&AuthorizedTask {
            task: TaskRef::new(TASK).unwrap(),
            principal: agent.principal().clone(),
            project: session.project().project_id,
            activation: Activation::UserIssued,
            validity: Validity::default(),
        })
        .unwrap();
        let mut grant = grant(session, source, &agent, ui.caller());
        configure(&mut grant);
        gate.issue_grant(&grant).unwrap();
        let (surface, apply) = prepare_note(session, &mut ui, &agent, source, 67);
        Self {
            service,
            gate,
            ui,
            clock,
            agent,
            source,
            surface,
            apply,
            root,
        }
    }
}

fn review_gateway(
    session: &ProjectSession,
    root: &Path,
    clock: &Arc<ManualClock>,
    human: CallerIdentity,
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
    let snapshots = Arc::new(MemorySnapshotSource::new());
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
        human,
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

fn prepare_note(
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

fn prepare_operation(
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

impl Owner {
    fn session(&self) -> &ProjectSession {
        self.service.app().workspace().session()
    }

    fn approve(&mut self) -> ApprovalRef {
        assert_eq!(self.ui.caller().origin(), OriginKind::TestFixture);
        let SurfaceDecision::Granted(approval) = self.ui.approve(self.surface).unwrap() else {
            panic!("review must grant the displayed digest");
        };
        let receipt = approval.receipt.unwrap();
        let surface = self.ui.surface(self.surface).unwrap();
        assert_eq!(receipt.proposal, *surface.proposal());
        assert_eq!(receipt.digest, *surface.digest());
        assert_eq!(receipt.expected_revision, surface.base_revision());
        assert_eq!(receipt.for_principal, *self.agent.principal());
        assert_eq!(receipt.task.as_ref(), surface.task());
        assert_eq!(receipt.grant.as_ref(), surface.grant());
        approval.approval
    }

    fn accept(&mut self) -> OperationId {
        // Request apply as the bound agent. The existing human/manual
        // application path does not require an ApproveToApply receipt.
        let result = self
            .ui
            .gateway_mut()
            .handle(&self.apply, self.agent.clone())
            .unwrap();
        let GatewayOutcome::Accepted { operation } = result else {
            panic!("expected Accepted, got {result:?}");
        };
        operation
    }

    #[allow(clippy::result_large_err)]
    fn commit(&mut self, operation: OperationId) -> Result<CommitReceipt, ErrorEnvelope> {
        let surface = self.ui.surface(self.surface).unwrap();
        self.service
            .app_mut()
            .workspace_mut()
            .session_mut()
            .commit_gateway_review(&self.gate, surface, operation)
    }

    #[allow(clippy::result_large_err)]
    fn undo(&mut self, operation: OperationId) -> Result<bool, ErrorEnvelope> {
        self.service
            .app_mut()
            .workspace_mut()
            .session_mut()
            .undo_gateway_review(
                &self.gate,
                self.ui.surface(self.surface).unwrap(),
                self.ui.caller(),
                operation,
            )
    }

    fn commits(&self) -> Vec<(u64, CommitRecord)> {
        let bytes = fs::read(self.root.path().join("commit.journal")).unwrap();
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

    fn head(&self) -> Vec<u8> {
        fs::read(self.root.path().join("project/HEAD")).unwrap()
    }

    fn observed(&self) -> Observed {
        let session = self.session();
        let controller = session.controller();
        Observed {
            project: session.project().clone(),
            revision: session.revision(),
            history: controller.history_states().cloned().collect(),
            saved: controller.saved().unwrap().clone(),
            head: self.head(),
            builds: session.engine().graph_builds(),
            commits: self.commits(),
        }
    }
}

#[derive(Debug, PartialEq)]
struct Observed {
    project: Project,
    revision: ProjectRevision,
    history: Vec<Project>,
    saved: SavedState,
    head: Vec<u8>,
    builds: u64,
    commits: Vec<(u64, CommitRecord)>,
}

fn assert_one_note(before: &Project, owner: &Owner) {
    let mut expected = before.clone();
    let id = NoteId::new(before.id_watermark);
    expected.id_watermark += 1;
    let notes = &mut expected.midi_sources.get_mut(&owner.source).unwrap().notes;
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
    assert_eq!(owner.session().project(), &expected);

    let surface = owner.ui.surface(owner.surface).unwrap();
    let [note] = surface.midi_notes() else {
        panic!(
            "expected one displayed addition, got {:?}",
            surface.midi_notes()
        )
    };
    assert_eq!(note.change, "added");
    assert_eq!(note.source, owner.source.to_tagged());
    assert_eq!(note.note, id.to_tagged());
    let [linked] = surface.linked_sources() else {
        panic!("expected one shared source")
    };
    assert_eq!(linked.source, owner.source.to_tagged());
    assert_eq!(linked.clips.len(), 2);
    for clip in before.clips.keys() {
        assert!(linked.clips.contains(&clip.to_tagged()));
    }
}

fn assert_receipt(
    owner: &Owner,
    operation: OperationId,
    approval: &ApprovalRef,
    receipt: &CommitReceipt,
) {
    let surface = owner.ui.surface(owner.surface).unwrap();
    let commits = owner.commits();
    let [(seq, record)] = commits.as_slice() else {
        panic!("expected one journaled commit")
    };
    assert_eq!(record.operation, Some(operation));
    assert_eq!(record.proposal.as_ref(), Some(surface.proposal()));
    assert_eq!(record.grant.as_ref(), surface.grant());
    assert_eq!(record.approval.as_ref(), Some(approval));
    assert_eq!(record.digest.as_deref(), Some(surface.digest().as_str()));
    assert_eq!(record.principal, *owner.agent.principal());
    assert_eq!(record.base_revision, surface.base_revision());
    assert_eq!(record.revision, owner.session().revision());
    let state: SnapshotEnvelope = serde_json::from_slice(&record.state).unwrap();
    assert_eq!(&state.project, owner.session().project());
    assert_eq!(receipt.operation, record.operation);
    assert_eq!(receipt.proposal, record.proposal);
    assert_eq!(receipt.project, state.project_id);
    assert_eq!(receipt.base_revision, record.base_revision);
    assert_eq!(receipt.revision, record.revision);
    assert_eq!(receipt.commit.raw(), u128::from(*seq));
    assert_eq!(receipt.journal_seq, *seq);
    assert_eq!(
        owner.gate.reconcile(operation),
        RetryOutcome::Settled(CommitOutcome::Committed(receipt.clone()))
    );

    let rows = owner.ui.operation_rows();
    let [row] = rows.as_slice() else {
        panic!("expected one review row")
    };
    assert_eq!(row.operation, Some(operation));
    assert_eq!(row.apply, Some(ApplyStatus::Committed));
    assert_eq!(
        row.commit,
        Some(CommitVerdict::Committed {
            commit: receipt.commit.to_tagged(),
            revision: receipt.revision.0,
            journal_seq: receipt.journal_seq,
        })
    );
    assert_eq!(row.engine, Some(EngineApplyState::Pending));
    assert!(row.saved.is_none());
}

#[test]
fn gateway_review_owner_commits_on_the_existing_live_writer_once() {
    let mut owner = Owner::new();
    let before = owner.observed();
    assert!(before.history.is_empty() && before.commits.is_empty());
    let baseline = owner.session().controller().baseline_identity();
    let approval = owner.approve();
    assert_eq!(owner.observed(), before);
    let row = &owner.ui.operation_rows()[0];
    assert_eq!(row.approval, Some(ApprovalStatus::Granted));
    assert!(row.apply.is_none() && row.commit.is_none());

    let operation = owner.accept();
    assert_eq!(owner.observed(), before);
    let row = &owner.ui.operation_rows()[0];
    assert_eq!(row.approval, Some(ApprovalStatus::Consumed));
    assert_eq!(row.apply, Some(ApplyStatus::CommitRequested));
    assert_eq!(row.commit, Some(CommitVerdict::Unknown));
    assert_eq!(owner.gate.reconcile(operation), RetryOutcome::Unknown);

    let receipt = owner.commit(operation).unwrap();
    let after = owner.observed();
    assert!(baseline.matches(owner.session().controller()));
    assert_one_note(&before.project, &owner);
    assert_eq!(after.revision.0, before.revision.0 + 1);
    assert_eq!(
        after.history.as_slice(),
        std::slice::from_ref(&before.project)
    );
    assert_eq!(
        owner.session().controller().undo_candidate(),
        Some(&before.project)
    );
    assert!(owner.session().controller().redo_candidate().is_none());
    assert_eq!(after.builds, before.builds + 1);
    assert_eq!(after.saved, before.saved);
    assert_eq!(after.head, before.head);
    assert_receipt(&owner, operation, &approval, &receipt);

    assert_eq!(owner.accept(), operation);
    assert_eq!(owner.commit(operation).unwrap(), receipt);
    assert_eq!(owner.observed(), after);
    assert!(owner.undo(operation).unwrap());
    let undone = owner.observed();
    assert_eq!(undone.project, before.project);
    assert!(baseline.matches(owner.session().controller()));
    assert_eq!(undone.revision.0, after.revision.0 + 1);
    assert!(owner.session().controller().undo_candidate().is_none());
    assert_eq!(
        owner.session().controller().redo_candidate(),
        Some(&after.project)
    );
    assert_eq!(undone.builds, after.builds + 1);
    assert_eq!(undone.saved, before.saved);
    assert_eq!(undone.head, before.head);
    assert_eq!(undone.commits.len(), 2);
    let (_, undo) = &undone.commits[1];
    assert_eq!(undo.principal, *owner.ui.caller().principal());
    assert!(undo.operation.is_none() && undo.proposal.is_none());
    assert_eq!(undo.base_revision, after.revision);
    assert_eq!(undo.revision, undone.revision);
    let state: SnapshotEnvelope = serde_json::from_slice(&undo.state).unwrap();
    assert_eq!(state.project, before.project);
    assert!(matches!(
        owner.undo(operation).unwrap_err().code,
        GatewayError::RevisionConflict { .. }
    ));
    assert_eq!(owner.commit(operation).unwrap(), receipt);
    assert_eq!(owner.observed(), undone);
}

#[test]
fn review_rechecks_revocation_and_expiry_after_acceptance() {
    for expire in [false, true] {
        let mut owner = Owner::new();
        owner.approve();
        let operation = owner.accept();
        let before = owner.observed();
        if expire {
            owner.clock.set(PolicyInstant::new(2_001));
        } else {
            owner
                .gate
                .revoke_grant(&GrantRef::new(GRANT).unwrap())
                .unwrap();
        }
        assert!(matches!(
            owner.commit(operation).unwrap_err().code,
            GatewayError::Denied {
                stage: AuthorizationStage::Commit,
                ..
            }
        ));
        assert!(matches!(
            owner.gate.reconcile(operation),
            RetryOutcome::Settled(CommitOutcome::Rejected { .. })
        ));
        assert_eq!(owner.observed(), before);
    }
}

#[test]
fn review_cas_observes_the_intervening_manual_edit() {
    let mut owner = Owner::new();
    owner.approve();
    let operation = owner.accept();
    let base = owner.session().revision();
    edit(
        owner.service.app_mut().workspace_mut().session_mut(),
        ProjectOp::SetProjectName {
            name: "Keep this edit".into(),
        },
    );
    let edited = owner.observed();
    let lease = owner.session().controller().revision_lease();
    assert_eq!(
        owner.commit(operation).unwrap_err().code,
        GatewayError::RevisionConflict {
            expected: base.0,
            actual: edited.revision.0
        }
    );
    assert_eq!(
        owner.gate.reconcile(operation),
        RetryOutcome::Settled(CommitOutcome::Conflicted {
            expected: base,
            actual: edited.revision
        })
    );
    assert!(lease.is_live());
    assert_eq!(owner.observed(), edited);
}

#[test]
fn review_cannot_follow_a_reopened_project_with_the_same_id_and_revision() {
    let mut owner = Owner::new();
    owner.approve();
    let operation = owner.accept();
    let before = owner.observed();
    owner.service.app_mut().project_reload().unwrap();
    let reopened = owner.observed();
    assert_eq!(reopened.project, before.project);
    assert_eq!(reopened.revision, before.revision);
    assert!(matches!(
        owner.commit(operation).unwrap_err().code,
        GatewayError::ProposalUnavailable { .. }
    ));
    assert_eq!(owner.gate.reconcile(operation), RetryOutcome::Unknown);
    assert_eq!(owner.observed(), reopened);
}

#[test]
fn equal_project_and_proposal_values_cannot_move_a_review_between_owners() {
    let mut first = Owner::new();
    first.approve();
    let old_operation = first.accept();
    let mut current = Owner::new();
    current.approve();
    let operation = current.accept();
    let old = first.ui.surface(first.surface).unwrap();
    let new = current.ui.surface(current.surface).unwrap();
    assert_eq!(old.project(), new.project());
    assert_eq!(old.proposal(), new.proposal());
    assert_eq!(old.digest(), new.digest());
    assert_eq!(old_operation, operation);
    let before = current.observed();
    let session = current.service.app_mut().workspace_mut().session_mut();
    assert!(matches!(
        session
            .commit_gateway_review(&current.gate, old, old_operation)
            .unwrap_err()
            .code,
        GatewayError::ApprovalInvalid { .. }
    ));
    assert_eq!(current.observed(), before);
    current.commit(operation).unwrap();
    assert_one_note(&before.project, &current);
    let committed = current.observed();
    let session = current.service.app_mut().workspace_mut().session_mut();
    assert!(matches!(
        session
            .undo_gateway_review(&current.gate, old, first.ui.caller(), old_operation)
            .unwrap_err()
            .code,
        GatewayError::ApprovalInvalid { .. }
    ));
    assert_eq!(current.observed(), committed);
    assert!(current.undo(operation).unwrap());
}

#[test]
fn an_unscoped_port_or_another_operation_cannot_settle_the_review() {
    let mut owner = Owner::new();
    owner.approve();
    let before = owner.observed();
    assert!(matches!(
        owner.commit(OperationId::new(0)).unwrap_err().code,
        GatewayError::ProposalUnavailable { .. }
    ));
    let operation = owner.accept();
    let proposal = owner.ui.surface(owner.surface).unwrap().proposal();
    assert!(matches!(
        CommitPort::commit(&*owner.gate, proposal).unwrap_err().code,
        GatewayError::Denied {
            stage: AuthorizationStage::Commit,
            ..
        }
    ));
    let (other_surface, other_apply) = prepare_note(
        owner.service.app().workspace().session(),
        &mut owner.ui,
        &owner.agent,
        owner.source,
        68,
    );
    assert!(matches!(
        owner.ui.approve(other_surface).unwrap(),
        SurfaceDecision::Granted(_)
    ));
    let GatewayOutcome::Accepted { operation: other } = owner
        .ui
        .gateway_mut()
        .handle(&other_apply, owner.agent.clone())
        .unwrap()
    else {
        panic!("expected second Accepted")
    };
    assert_ne!(other, operation);
    assert!(matches!(
        owner.commit(other).unwrap_err().code,
        GatewayError::ApprovalInvalid { .. }
    ));
    assert_eq!(owner.observed(), before);
    assert_eq!(owner.gate.reconcile(other), RetryOutcome::Unknown);
    assert_eq!(owner.gate.reconcile(operation), RetryOutcome::Unknown);
    assert_eq!(owner.commit(operation).unwrap().operation, Some(operation));
    assert_one_note(&before.project, &owner);
}

#[test]
fn review_requires_approval_and_the_original_digest_before_acceptance() {
    let mut owner = Owner::new();
    let before = owner.observed();
    let waiting = owner
        .ui
        .gateway_mut()
        .handle(&owner.apply, owner.agent.clone())
        .unwrap();
    assert!(matches!(waiting, GatewayOutcome::ApprovalRequired { .. }));
    let operation = owner.ui.operation_rows()[0].operation.unwrap();
    assert!(matches!(
        owner.commit(operation).unwrap_err().code,
        GatewayError::ApprovalInvalid { .. }
    ));
    owner.approve();
    let mut stale = owner.apply.clone();
    stale["args"]["digest"] = json!("sha256:stale");
    assert!(matches!(
        owner
            .ui
            .gateway_mut()
            .handle(&stale, owner.agent.clone())
            .unwrap_err()
            .code,
        GatewayError::DigestMismatch { .. }
    ));
    assert_eq!(owner.observed(), before);
    let operation = owner.accept();
    owner.commit(operation).unwrap();
    assert_one_note(&before.project, &owner);
}

#[test]
fn manual_apply_cannot_substitute_for_the_bound_agent_receipt() {
    let mut owner = Owner::new();
    owner.approve();
    let before = owner.observed();
    let manual = owner.ui.apply(owner.surface).unwrap();
    assert_eq!(manual.verdict, CommitVerdict::Unknown);
    assert!(matches!(
        owner.commit(manual.operation).unwrap_err().code,
        GatewayError::ApprovalInvalid { .. }
    ));
    assert_eq!(owner.observed(), before);
}

#[test]
fn session_review_does_not_commit_a_delegated_apply() {
    let mut owner = Owner::with_grant(|grant| {
        grant.approval_policy = ApprovalPolicy::DelegatedApply;
        grant.limits.apply_budget = Some(1);
    });
    owner.approve();
    let operation = owner.accept();
    let before = owner.observed();
    assert!(matches!(
        owner.commit(operation).unwrap_err().code,
        GatewayError::ApprovalInvalid { .. }
    ));
    assert_eq!(owner.gate.reconcile(operation), RetryOutcome::Unknown);
    assert_eq!(owner.observed(), before);
    let grant = owner
        .ui
        .grant_explanation(&GrantRef::new(GRANT).unwrap())
        .unwrap();
    assert_eq!(grant.budget.applies_consumed, 0);
}

#[test]
fn a_valid_clip_approval_cannot_use_the_note_writer_scope() {
    const MUTE: &str = "synvelis.clip.mute";
    let mut owner = Owner::with_grant(|grant| {
        grant.capabilities.insert(capability(MUTE));
    });
    let session = owner.service.app().workspace().session();
    let clip = session.project().clips.keys().next().unwrap();
    (owner.surface, owner.apply) = prepare_operation(
        session,
        &mut owner.ui,
        &owner.agent,
        &json!({
            "capability": capability(MUTE),
            "target": {"shape": "resource", "kind": "clip", "id": clip.to_tagged()},
            "args": {"muted": true}
        }),
    );
    owner.approve();
    let operation = owner.accept();
    let before = owner.observed();
    assert!(matches!(
        owner.commit(operation).unwrap_err().code,
        GatewayError::Denied {
            stage: AuthorizationStage::Commit,
            ..
        }
    ));
    assert_eq!(owner.gate.reconcile(operation), RetryOutcome::Unknown);
    assert_eq!(owner.observed(), before);
}

#[test]
fn review_undo_cannot_rewind_a_later_manual_edit_or_run_as_the_agent() {
    let mut owner = Owner::new();
    owner.approve();
    let operation = owner.accept();
    owner.commit(operation).unwrap();
    let committed = owner.observed();
    let session = owner.service.app_mut().workspace_mut().session_mut();
    assert!(matches!(
        session
            .undo_gateway_review(
                &owner.gate,
                owner.ui.surface(owner.surface).unwrap(),
                &owner.agent,
                operation
            )
            .unwrap_err()
            .code,
        GatewayError::Denied { .. }
    ));
    assert_eq!(owner.observed(), committed);
    edit(
        owner.service.app_mut().workspace_mut().session_mut(),
        ProjectOp::SetProjectName {
            name: "Later".into(),
        },
    );
    let edited = owner.observed();
    assert!(matches!(
        owner.undo(operation).unwrap_err().code,
        GatewayError::RevisionConflict { .. }
    ));
    assert_eq!(owner.observed(), edited);
}

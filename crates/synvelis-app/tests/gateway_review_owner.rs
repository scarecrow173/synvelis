//! Headless writer contract. The GW-09 test adapter stays `TestFixture`.
//! Native delivery and local confirmation require separate evidence.

#[path = "common/gateway_review.rs"]
mod fixture;

use std::sync::Arc;

use fixture::*;
use serde_json::{Value, json};
use synvelis_app::AppService;
use synvelis_gateway::fixture::FixtureAdapter;
use synvelis_gateway::*;
use synvelis_project::controller::ProjectBaselineIdentity;
use synvelis_project::{NoteId, Project, ProjectOp, SnapshotEnvelope, SourceId};
use synvelis_workspace::{
    CommitVerdict, EngineApplyState, GatewayUi, ProjectSession, SurfaceDecision,
};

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
        let (app, source) = open_project(
            &bundle,
            ruviform_ui::BackendReport::available("test", "headless".into()),
        );
        let service = AppService::new(app);
        let session = service.app().workspace().session();
        let adapter = FixtureAdapter::for_testing();
        let agent = adapter.agent("note-agent").unwrap();
        let human = adapter.human("reviewer").unwrap();
        let clock = Arc::new(ManualClock::new(PolicyInstant::new(1_000)));
        let (mut ui, gate) = review_gateway(session, root.path(), &clock, human, Arc::default());
        gate.issue_task(&AuthorizedTask {
            task: TaskRef::new(TASK).unwrap(),
            principal: agent.principal().clone(),
            project: session.project().project_id,
            activation: Activation::UserIssued,
            validity: Validity::default(),
        })
        .unwrap();
        let mut grant = grant(session, source, &agent, ui.caller().principal());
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
        commits(self.root.path())
    }

    fn observed(&self) -> Observed {
        observe(self.session(), self.root.path())
    }
}

#[test]
fn a_fixture_human_cannot_be_used_as_the_native_review_caller() {
    let mut owner = Owner::new();
    let before = owner.observed();
    let proposal = owner.ui.surface(owner.surface).unwrap().proposal().clone();
    let proposals = owner.ui.proposals().clone();
    let credential = owner
        .ui
        .issue_connection(PermitSpec {
            channel: McpChannel::Control,
            principal: owner.ui.caller().principal().clone(),
            project: owner.session().project().project_id,
            task: None,
            grant: None,
            ttl_ms: None,
        })
        .unwrap();
    let result = owner.ui.bind_note_review(
        owner.gate,
        owner.surface,
        AdapterId::new(8),
        &credential.secret,
    );
    assert!(
        matches!(result, Err(synvelis_workspace::GatewayUiError::Gateway(e)) if e.message.contains("a local agent must own"))
    );
    assert!(proposals.view(&proposal).unwrap().approval.is_none());
    assert_eq!(
        observe(owner.service.app().workspace().session(), owner.root.path()),
        before
    );
}

fn assert_one_note(before: &Project, owner: &Owner) {
    let expected = expected_project(before, owner.source);
    let id = NoteId::new(before.id_watermark);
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

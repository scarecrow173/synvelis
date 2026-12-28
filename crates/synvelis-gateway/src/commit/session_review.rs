//! Session-only authority for an existing, explicit one-note proposal.
//! No caller, seal or reusable manual credential leaves this binding.

use super::{
    ApprovalStatus, AuthorizationDecision, AuthorizationStage, CommitGate, ErrorEnvelope,
    GatewayError, MutexFence, OperationRequest, PrincipalKind, ProjectBaselineIdentity,
    ProjectController, ProjectOp, ProposalRef, Value, prepared_effects,
};
use crate::{
    APPLY_ID, APPROVE_ID, AdapterId, ApprovalRecord, ApprovalRef, CapabilityOperation, CommitFence,
    Gateway, GatewayOutcome, McpChannel, OperationId, OriginKind, PermitStore, PolicyClock,
    PolicyStore, ProposalEngine, ProposalStatus,
};
use std::sync::{Arc, Mutex};
use synvelis_project::controller::ProjectRevisionLease;

type SessionGate = CommitGate<MutexFence, ProjectBaselineIdentity>;

/// Borrowed inputs from a single local UI composition. The credential is
/// checked against the existing trusted store and never retained.
pub struct ReviewBinding<'a> {
    /// The original proposal executor registered with the gateway.
    pub engine: &'a Arc<ProposalEngine>,
    /// Policy from the displayed scope.
    pub policy: &'a Arc<dyn PolicyStore>,
    /// The host's existing permit store.
    pub permits: &'a Arc<Mutex<Box<dyn PermitStore>>>,
    /// An already provisioned, in-process control credential.
    pub credential: &'a str,
    /// The host adapter that verifies the credential.
    pub adapter: AdapterId,
    /// The host's policy clock.
    pub clock: &'a Arc<dyn PolicyClock>,
}

/// Two separately bound requests. Only the exact approval runs as the
/// verified reviewer. Apply retains the original agent, task and grant.
pub struct LocalReview {
    gate: Arc<SessionGate>,
    engine: Arc<ProposalEngine>,
    permits: Arc<Mutex<Box<dyn PermitStore>>>,
    permit: String,
    clock: Arc<dyn PolicyClock>,
    proposal: ProposalRef,
    approve: OperationRequest,
    apply: OperationRequest,
    approval: Option<ApprovalRef>,
    undone: Option<ProjectRevisionLease>,
}

fn refused(reason: &str) -> ErrorEnvelope {
    GatewayError::ApprovalInvalid {
        reason: reason.to_owned(),
    }
    .into()
}

#[allow(clippy::result_large_err)]
impl LocalReview {
    /// Bind the two requests without invoking either one.
    ///
    /// # Errors
    /// A foreign owner, credential, registration or unsupported proposal.
    pub fn bind(
        gate: Arc<SessionGate>,
        gateway: &mut Gateway,
        binding: &ReviewBinding<'_>,
        proposal: &ProposalRef,
        approval_wire: &Value,
        apply: OperationRequest,
    ) -> Result<Self, ErrorEnvelope> {
        if apply.caller().authority_class() != crate::CallerClass::UnattendedDelegated {
            return Err(refused("a local agent must own the proposal"));
        }
        if !Arc::ptr_eq(&gate.deps.proposals, &binding.engine.proposal_store())
            || !Arc::ptr_eq(&gate.deps.policy, binding.policy)
            || !Arc::ptr_eq(gate.deps.evaluator.store(), binding.policy)
        {
            return Err(refused("review belongs to a different authority"));
        }
        let (permit, human) = crate::mcp_permit::verify_caller(
            binding
                .permits
                .lock()
                .map_err(|_| refused("permit store unavailable"))?
                .as_ref(),
            binding.credential,
            McpChannel::Control,
            binding.clock.now(),
            binding.adapter,
        )
        .filter(|(permit, caller)| {
            permit.project == gate.project
                && caller.origin() == OriginKind::ManualUi
                && caller.principal().kind() == PrincipalKind::Human
        })
        .ok_or_else(|| refused("no verified local reviewer for this project"))?;
        let approve = gateway.bind(Gateway::parse_wire(approval_wire)?, human)?;
        if approve.capability().id.as_str() != APPROVE_ID
            || apply.capability().id.as_str() != APPLY_ID
            || approve.project() != gate.project
            || apply.project() != gate.project
            || approve.expected_revision() != apply.expected_revision()
            || approve.args() != apply.args()
            || approve.args()["proposal"] != proposal.as_str()
        {
            return Err(refused(
                "approval and apply do not identify the same review",
            ));
        }
        let review = Self {
            gate,
            engine: binding.engine.clone(),
            permits: binding.permits.clone(),
            permit: permit.permit,
            clock: binding.clock.clone(),
            proposal: proposal.clone(),
            approve,
            apply,
            approval: None,
            undone: None,
        };
        review.check_handlers(gateway)?;
        Ok(review)
    }

    fn check_handlers(&self, gateway: &Gateway) -> Result<(), ErrorEnvelope> {
        let expected: Arc<dyn CapabilityOperation> = self.engine.clone();
        for request in [&self.approve, &self.apply] {
            let registration = gateway.registry().resolve(request.capability())?;
            if !registration
                .handler
                .as_ref()
                .is_some_and(|actual| Arc::ptr_eq(actual, &expected))
            {
                return Err(refused("proposal handler belongs to a different owner"));
            }
        }
        Ok(())
    }

    /// The original session gate, including its ledger and fence.
    #[must_use]
    pub fn gate(&self) -> &Arc<SessionGate> {
        &self.gate
    }

    fn check_reviewer(&self) -> Result<(), ErrorEnvelope> {
        let permits = self
            .permits
            .lock()
            .map_err(|_| refused("permit store unavailable"))?;
        if permits.record(&self.permit).is_some_and(|current| {
            current.channel == McpChannel::Control
                && current.project == self.gate.project
                && &current.principal == self.approve.caller().principal()
                && current.live(self.clock.now())
        }) {
            Ok(())
        } else {
            Err(refused("local review authority expired or revoked"))
        }
    }

    /// Recheck the displayed proposal with the non-consuming apply policy.
    ///
    /// # Errors
    /// The session, revision, proposal, grant or task is no longer current.
    pub fn check(&self, controller: &ProjectController) -> Result<(), ErrorEnvelope> {
        self.gate.check_owner(controller)?;
        self.check_reviewer()?;
        let expected = self
            .apply
            .expected_revision()
            .ok_or_else(|| refused("missing base revision"))?;
        if expected != controller.live_revision() {
            return Err(GatewayError::RevisionConflict {
                expected: expected.0,
                actual: controller.live_revision().0,
            }
            .into());
        }
        let view = self
            .gate
            .deps
            .proposals
            .view(&self.proposal)
            .ok_or_else(|| refused("proposal unavailable"))?;
        let record = view
            .record
            .as_ref()
            .ok_or_else(|| refused("proposal no longer prepared"))?;
        if view.status != ProposalStatus::Prepared
            || view.changeset.base.project != self.gate.project
            || view.changeset.base.revision != expected
            || self.apply.args()["digest"] != view.changeset.digest.as_str()
            || self.apply.caller() != record.request.caller()
            || self.apply.task() != record.request.task()
            || self.apply.grant() != record.request.grant()
            || !matches!(record.project_op(), Some(ProjectOp::AddMidiNote { .. }))
            || self.gate.diverged()
        {
            return Err(refused("review no longer matches the prepared MIDI note"));
        }
        let effects = prepared_effects(
            &record.prepared.effects,
            vec![self.apply.capability().clone()],
            record.prepared.unsupported.clone(),
        );
        match self.gate.deps.evaluator.evaluate_effects(
            &self.apply,
            AuthorizationStage::RequestApply,
            &self.gate.deps.apply_capability,
            &effects.scoped,
        ) {
            AuthorizationDecision::ApprovalRequired => Ok(()),
            AuthorizationDecision::Deny { reason } => Err(refused(&reason)),
            AuthorizationDecision::PermitForStage => {
                Err(refused("requires an ApproveToApply grant"))
            }
        }
    }

    /// Issue only the bound approval through the installed proposal engine.
    /// Serialize its final validity check with task and grant revocation.
    ///
    /// # Errors
    /// Stale or already approved scope, or the gateway's refusal.
    pub fn approve(
        &mut self,
        controller: &ProjectController,
        gateway: &mut Gateway,
    ) -> Result<ApprovalRecord, ErrorEnvelope> {
        let approval = self.gate.fence.section(|| {
            self.check(controller)?;
            self.check_handlers(gateway)?;
            if self
                .gate
                .deps
                .proposals
                .view(&self.proposal)
                .and_then(|view| view.approval)
                .is_some_and(|a| a.status != ApprovalStatus::Requested)
            {
                return Err(refused("proposal already has an approval decision"));
            }
            let GatewayOutcome::Completed { result } = gateway.invoke(&self.approve)? else {
                return Err(refused("approval was not completed"));
            };
            self.gate
                .deps
                .proposals
                .view(&self.proposal)
                .and_then(|view| view.approval)
                .filter(|record| {
                    record.status == ApprovalStatus::Granted
                        && result["approval"] == record.approval.as_str()
                        && record.receipt.as_ref().is_some_and(|receipt| {
                            &receipt.approved_by == self.approve.caller().principal()
                                && receipt.proposal == self.proposal
                                && self.apply.args()["digest"] == receipt.digest.as_str()
                                && Some(receipt.expected_revision) == self.apply.expected_revision()
                        })
                })
                .ok_or_else(|| refused("missing or mismatched approval receipt"))
        })?;
        self.approval = Some(approval.approval.clone());
        Ok(approval)
    }

    /// Invoke the original agent request only for this approval receipt.
    ///
    /// # Errors
    /// Retired review, different receipt or gateway refusal.
    pub fn accept(
        &self,
        controller: &ProjectController,
        gateway: &mut Gateway,
    ) -> Result<OperationId, ErrorEnvelope> {
        self.gate.fence.section(|| {
            self.check(controller)?;
            self.check_handlers(gateway)?;
            let current = self
                .gate
                .deps
                .proposals
                .view(&self.proposal)
                .and_then(|v| v.approval)
                .ok_or_else(|| refused("approval missing"))?;
            if current.status != ApprovalStatus::Granted
                || self.approval.as_ref() != Some(&current.approval)
            {
                return Err(refused("approval no longer matches the confirmed review"));
            }
            match gateway.invoke(&self.apply)? {
                GatewayOutcome::Accepted { operation }
                    if operation == self.apply.operation_id() =>
                {
                    Ok(operation)
                }
                _ => Err(refused("apply was not accepted for this review")),
            }
        })
    }

    /// Undo only the still-current reviewed commit on the existing writer.
    ///
    /// # Errors
    /// The same owner, history and journal failures as the session gate.
    pub fn undo(
        &mut self,
        controller: &mut ProjectController,
        operation: OperationId,
    ) -> Result<bool, ErrorEnvelope> {
        self.check_reviewer()?;
        if operation != self.apply.operation_id() || self.approval.is_none() {
            return Err(refused("cannot undo a different review"));
        }
        let changed =
            self.gate
                .undo_review(controller, self.approve.caller(), operation, &self.proposal)?;
        if changed {
            self.undone = Some(controller.revision_lease());
        }
        Ok(changed)
    }

    /// Redo only the immediate undo performed by this review.
    ///
    /// # Errors
    /// Missing or moved undo tip, different owner, or journal failure.
    pub fn redo(&mut self, controller: &mut ProjectController) -> Result<bool, ErrorEnvelope> {
        self.check_reviewer()?;
        let changed = self.gate.history_step(
            self.approve.caller(),
            || {
                self.gate.check_owner(controller)?;
                if !self
                    .undone
                    .as_ref()
                    .is_some_and(|lease| controller.owns_revision_lease(lease))
                {
                    return Err(refused("the reviewed undo is no longer at the history tip"));
                }
                Ok(controller)
            },
            ProjectController::redo,
        )?;
        self.undone = None;
        Ok(changed)
    }
}

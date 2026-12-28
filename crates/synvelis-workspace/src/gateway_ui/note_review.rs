//! A local review consumes one already opened approval surface. The host
//! lends it the current session on every action, never a project snapshot.

use super::{
    APPLY_ID, APPROVE_ID, AdapterId, ApprovalStatus, ApprovalSurface, Gateway, GatewayError,
    GatewayUi, GatewayUiError, OperationId, SurfaceDecision, expected_revision,
};
use crate::ProjectSession;
use crate::session::ReviewStep;
use serde_json::json;
use std::sync::Arc;
use synvelis_gateway::commit::{LocalReview, ReviewBinding};
use synvelis_gateway::{CommitGate, CommitReceipt, MutexFence};
use synvelis_project::controller::ProjectBaselineIdentity;

/// An explicit local MIDI review, retaining its UI, original gate identity
/// and real approval decision. Its caller is never promoted to human.
pub struct GatewayNoteReview {
    ui: GatewayUi,
    id: u64,
    binding: LocalReview,
}

fn unavailable(reason: &str) -> GatewayUiError {
    GatewayUiError::Gateway(
        GatewayError::ApprovalInvalid {
            reason: reason.to_owned(),
        }
        .into(),
    )
}

impl GatewayUi {
    /// Seal one local agent's open surface. Only the existing, separately
    /// verified manual control permit can authorize its approval and undo.
    /// No approval, apply, grant or connection is issued here.
    ///
    /// # Errors
    /// Unscoped, unsupported, already decided, or foreign review.
    pub fn bind_note_review(
        mut self,
        gate: Arc<CommitGate<MutexFence, ProjectBaselineIdentity>>,
        id: u64,
        adapter: AdapterId,
        credential: &str,
    ) -> Result<GatewayNoteReview, GatewayUiError> {
        self.refresh_surface(id)?;
        let s = self.surface(id).ok_or(GatewayUiError::UnknownSurface(id))?;
        if !s.originates_from(gate.as_ref())
            || !Arc::ptr_eq(&self.proposals, &self.proposal_engine.proposal_store())
            || !matches!(s.decision(), SurfaceDecision::Pending)
            || !matches!(s.approval_status(), None | Some(ApprovalStatus::Requested))
            || s.apply_status().is_some()
            || !s.diff_complete()
            || !matches!(s.commands(), [command] if command.capability == "synvelis.midi.note.add")
            || !matches!(s.midi_notes(), [note] if note.change == "added")
        {
            return Err(unavailable(
                "requires a pending local MIDI note from this session gate",
            ));
        }
        let (Some(task), Some(grant)) = (s.task(), s.grant()) else {
            return Err(unavailable("no explicit task and grant"));
        };
        let (task, grant) = (task.clone(), grant.clone());
        let (project, proposal) = (s.project(), s.proposal().clone());
        let args = json!({"proposal": proposal.as_str(), "digest": s.digest().as_str()});
        let base = expected_revision(s.base_revision());
        let approval_wire = self.wire(APPROVE_ID, project, &args, &base);
        let mut apply_wire = self.wire(APPLY_ID, project, &args, &base);
        apply_wire["task"] = json!(task.as_str());
        apply_wire["grant"] = json!(grant.as_str());
        let apply = self
            .gateway
            .bind(
                Gateway::parse_wire(&apply_wire).map_err(GatewayUiError::Gateway)?,
                self.caller.clone(),
            )
            .map_err(GatewayUiError::Gateway)?;
        let binding = LocalReview::bind(
            gate,
            &mut self.gateway,
            &ReviewBinding {
                engine: &self.proposal_engine,
                policy: &self.policy,
                permits: &self.permits,
                credential,
                adapter,
                clock: &self.clock,
            },
            &proposal,
            &approval_wire,
            apply,
        )
        .map_err(GatewayUiError::Gateway)?;
        self.note_proposal(proposal);
        Ok(GatewayNoteReview {
            ui: self,
            id,
            binding,
        })
    }
}

impl GatewayNoteReview {
    /// Return the original UI when its host retires a review.
    #[must_use]
    pub fn into_ui(self) -> GatewayUi {
        self.ui
    }

    /// Current status for the task explicitly named by the surface.
    #[must_use]
    pub fn task(&self) -> Option<synvelis_gateway::AuthorizedTask> {
        self.ui.policy.task(self.surface().task()?)
    }

    /// Read the same policy clock used for this card's expiry projections.
    #[must_use]
    pub fn now(&self) -> synvelis_gateway::PolicyInstant {
        self.ui.clock.now()
    }

    /// Engine events are independent of a journaled commit.
    #[must_use]
    pub fn engine_state(&self) -> Option<super::EngineApplyState> {
        self.ui
            .operation_rows()
            .into_iter()
            .find(|row| &row.proposal == self.surface().proposal())
            .and_then(|row| row.engine)
    }

    /// The one pinned, never replaced review card.
    #[must_use]
    pub fn surface(&self) -> &ApprovalSurface {
        &self.ui.surfaces[&self.id]
    }

    /// Refresh policy projections without changing the pin.
    ///
    /// # Errors
    /// Stale session, proposal or authority.
    pub fn check(&mut self, session: &ProjectSession) -> Result<(), GatewayUiError> {
        self.ui.refresh_surface(self.id)?;
        self.binding
            .check(session.controller())
            .map_err(GatewayUiError::Gateway)
    }

    /// Submit the local decision through the reviewer's bound approval request.
    ///
    /// # Errors
    /// Authority or gateway rejection. Does not touch history or live content.
    pub fn approve(&mut self, session: &ProjectSession) -> Result<(), GatewayUiError> {
        self.ui.refresh_surface(self.id)?;
        let record = self
            .binding
            .approve(session.controller(), &mut self.ui.gateway)
            .map_err(GatewayUiError::Gateway)?;
        self.ui
            .set_decision(self.id, SurfaceDecision::Granted(record));
        self.ui.refresh_surface(self.id)
    }

    /// Request apply as the preparing agent, consuming the exact approval.
    ///
    /// # Errors
    /// Stale or missing approval, or gateway refusal.
    pub fn accept(&mut self, session: &ProjectSession) -> Result<OperationId, GatewayUiError> {
        self.ui.refresh_surface(self.id)?;
        self.binding
            .accept(session.controller(), &mut self.ui.gateway)
            .map_err(GatewayUiError::Gateway)
    }

    /// Settle the accepted operation through the existing single writer.
    ///
    /// # Errors
    /// Re-authorization, CAS, history or journal failure.
    pub fn commit(
        &mut self,
        session: &mut ProjectSession,
        operation: OperationId,
    ) -> Result<CommitReceipt, GatewayUiError> {
        let result = session.commit_gateway_review(self.binding.gate(), self.surface(), operation);
        self.ui.refresh_surface(self.id)?;
        result.map_err(GatewayUiError::Gateway)
    }

    /// Undo the reviewed tip once.
    ///
    /// # Errors
    /// Wrong owner, moved tip or history failure.
    pub fn undo(
        &mut self,
        session: &mut ProjectSession,
        operation: OperationId,
    ) -> Result<bool, GatewayUiError> {
        session
            .step_note_history(&mut self.binding, ReviewStep::Undo(operation))
            .map_err(GatewayUiError::Gateway)
    }

    /// Redo the review's immediate undo once.
    ///
    /// # Errors
    /// Wrong owner, moved tip or history failure.
    pub fn redo(&mut self, session: &mut ProjectSession) -> Result<bool, GatewayUiError> {
        session
            .step_note_history(&mut self.binding, ReviewStep::Redo)
            .map_err(GatewayUiError::Gateway)
    }
}

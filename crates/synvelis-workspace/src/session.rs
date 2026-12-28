//! Project session — the single project source of truth plus the
//! transport stub and the engine port proving RT/graph separation
//! (WS-A scope 5, SF-03 slice 5).
//!
//! [`ProjectSession`] owns the sole `ProjectController`. Views read
//! projections from it; every mutation flows through routed commands.
//! A successful mutation advances the live revision and notifies the
//! attached [`EnginePort`] — [`EngineStub`] by default, a real
//! routing engine when the composition root injects one. Dock/
//! layout/focus operations never touch either.

use synvelis_gateway::{
    CallerIdentity, CommitFence, CommitGate, CommitReceipt, ErrorEnvelope, GatewayError,
    OperationId,
};
use synvelis_project::controller::ProjectBaselineIdentity;
use synvelis_project::controller::history_provenance::{
    HistoryContentProvenance, PluginStateProvenanceAnnotation, ProvenanceAnnotationOutcome,
};
use synvelis_project::merge::{
    ResolveIntent, ResolveOutcome, ResolveReceipt, ResolveServices, apply_resolution,
};
use synvelis_project::{
    ApplyJournal, Command, Error, Operation, ParameterTargetId, Project, ProjectController,
    ProjectOp, ProjectRevision, ProjectStore, SavedState, SnapshotCancel,
};

use crate::control::takes::merge::{
    AutomationCompReceipt, AutomationMergeError, AutomationMergeReceipt, PreparedAutomationComp,
    PreparedAutomationMerge,
};
use crate::control::{
    ControlSession, GestureEnd, PreparedRecordingCommit, RecordCommitError, RecordingOutcome,
    RecordingTransactionId,
};
use crate::gateway_ui::ApprovalSurface;

#[derive(Clone, Copy)]
pub(crate) enum ReviewStep {
    Undo(OperationId),
    Redo,
}

/// Transport playback state — a stub, but a real concept that view
/// commands must not confuse with project mutations.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TransportState {
    /// Whether transport is rolling.
    pub playing: bool,
    /// Current playhead in ticks (arbitrary timeline unit).
    pub position_ticks: i64,
}

/// The session's engine boundary. Implementations receive the
/// committed [`Project`] snapshot and its [`ProjectRevision`] every
/// time a project command, undo, or redo advances the live revision —
/// never for view/layout/focus state, which lives outside the
/// project. Engine-side build failures are recorded as engine
/// evidence; they must not propagate into the session (the project
/// commit already succeeded and the engine's last-good stays live).
pub trait EnginePort {
    /// A caller-driven engine can latch its current frame on an explicit
    /// Stop without a graph rebuild. Independently clocked outputs continue.
    fn on_transport_stopped(&mut self) {}

    /// A committed project revision advanced. Called after every
    /// successful apply/undo/redo — synchronously, on the session's
    /// thread.
    fn on_project_revision(&mut self, project: &Project, revision: ProjectRevision);

    /// Session-originated revision with the actual loaded project owner.
    /// Legacy engines may ignore the owner; bundle readers must bind it
    /// independently before treating the snapshot as read authority.
    fn on_project_revision_for_owner(
        &mut self,
        project: &Project,
        revision: ProjectRevision,
        _owner: &synvelis_project::controller::ProjectBaselineIdentity,
    ) {
        self.on_project_revision(project, revision);
    }

    /// Non-RT media admission before changing a frozen binding through history.
    /// A port without a verified media root must reject this transition rather
    /// than silently restoring an unavailable original or an unverified WAV.
    ///
    /// # Errors
    /// The default port cannot authorize a changed frozen binding.
    fn preflight_frozen_history(
        &self,
        current: &Project,
        candidate: &Project,
    ) -> Result<(), Error> {
        if current.frozen_tracks == candidate.frozen_tracks {
            Ok(())
        } else {
            Err(Error::IllegalTransition(
                "frozen history requires a verified media root".into(),
            ))
        }
    }

    /// Committed-revision notifications delivered so far — the
    /// WS-A "graph build" counter. This counts *notifications*, not
    /// activations: consult the engine's own receipt/source map for
    /// activation evidence.
    fn graph_builds(&self) -> u64;

    /// The project revision the engine last observed.
    fn last_built_revision(&self) -> ProjectRevision;
}

/// Stands in for the audio engine's graph builder. `graph_builds`
/// counts graph (re)builds; it only ever advances when the project
/// revision advances — proving view/layout changes do not rebuild.
/// This is the default [`EnginePort`]; production wiring injects a
/// real routing engine (e.g. `synvelis-app`'s session routing
/// adapter) via [`ProjectSession::set_engine`].
#[derive(Debug, Clone, Default)]
pub struct EngineStub {
    /// Number of graph builds performed.
    pub graph_builds: u64,
    /// Project revision the current graph was built from.
    pub last_built_revision: ProjectRevision,
}

impl EngineStub {
    /// Rebuilds the graph for `revision`.
    pub fn on_project_revision(&mut self, revision: ProjectRevision) {
        self.graph_builds += 1;
        self.last_built_revision = revision;
    }
}

impl EnginePort for EngineStub {
    fn on_project_revision(&mut self, _project: &Project, revision: ProjectRevision) {
        self.on_project_revision(revision);
    }

    fn graph_builds(&self) -> u64 {
        self.graph_builds
    }

    fn last_built_revision(&self) -> ProjectRevision {
        self.last_built_revision
    }
}

/// The one canonical project session.
pub struct ProjectSession {
    controller: ProjectController,
    transport: TransportState,
    engine: Box<dyn EnginePort>,
    control: ControlSession,
}

impl ProjectSession {
    /// Wraps `controller` — the only project source of truth.
    /// The engine defaults to [`EngineStub`]; attach a real engine
    /// with [`ProjectSession::set_engine`].
    #[must_use]
    pub fn new(controller: ProjectController) -> Self {
        Self {
            controller,
            transport: TransportState::default(),
            engine: Box::new(EngineStub::default()),
            control: ControlSession::default(),
        }
    }

    /// Wraps `controller` with `engine` already attached.
    #[must_use]
    pub fn with_engine(controller: ProjectController, engine: Box<dyn EnginePort>) -> Self {
        Self {
            controller,
            transport: TransportState::default(),
            engine,
            control: ControlSession::default(),
        }
    }

    /// Replaces the session's engine port. The new engine starts
    /// with no build history — attach it before the first project
    /// mutation you want it to observe.
    pub fn set_engine(&mut self, engine: Box<dyn EnginePort>) {
        self.engine = engine;
    }

    /// The project controller (read access for projections).
    #[must_use]
    pub fn controller(&self) -> &ProjectController {
        &self.controller
    }

    /// Mutable controller access for undo/redo/save flows. This unrestricted
    /// borrow can also move out the owner, so ongoing read-side leases retire
    /// before exposing it. Use the session's ordinary commands when a failed
    /// edit must leave a live observation intact.
    #[must_use]
    pub fn controller_mut(&mut self) -> &mut ProjectController {
        self.control.retire_automation_merge_basis();
        self.controller.retire_revision_lease();
        &mut self.controller
    }

    /// Saves the current controller's snapshot without exposing a controller
    /// replacement or reload. Saving does not edit the automation lanes. A
    /// retained take at this exact revision can request a fresh preview;
    /// an earlier approval cannot straddle the save.
    ///
    /// # Errors
    /// Propagates the controller's validation or store error (including a
    /// conflicting HEAD). On failure the existing takes remain available for
    /// inspection but cannot authorize a write against the uncertain basis.
    pub fn save_snapshot(&mut self, store: &mut dyn ProjectStore) -> Result<SavedState, Error> {
        self.control.retire_automation_merge();
        let result = self.controller.save(store);
        if result.is_err() {
            self.control.retire_automation_merge_basis();
        }
        result
    }

    /// Accept a deferred save's durable receipt without changing Live control
    /// or invalidating a take preview for a later Live revision.
    ///
    /// # Errors
    /// The receipt does not advance the current controller's saved state.
    pub fn adopt_frozen_head(
        &mut self,
        receipt: synvelis_project::store::FrozenSaveHead,
    ) -> Result<SavedState, Error> {
        self.controller.adopt_frozen_head(receipt)
    }

    /// Annotates the exact saved head's history metadata without exposing
    /// a mutable controller. Neither automation points nor revisions change.
    #[must_use]
    pub fn annotate_plugin_state_provenance(
        &mut self,
        annotation: &PluginStateProvenanceAnnotation,
    ) -> ProvenanceAnnotationOutcome {
        self.controller.annotate_plugin_state_provenance(annotation)
    }

    /// The transport stub.
    #[must_use]
    pub fn transport(&self) -> &TransportState {
        &self.transport
    }

    /// The session's engine port.
    #[must_use]
    pub fn engine(&self) -> &dyn EnginePort {
        self.engine.as_ref()
    }

    /// The session-scoped parameter-control state (issue #40): UI
    /// modes, arms, gestures, recording transaction, observations.
    /// Never persisted, never a project mutation by itself.
    #[must_use]
    pub fn control(&self) -> &ControlSession {
        &self.control
    }

    /// Mutable control-session access (mode/arm/transport/gesture).
    #[must_use]
    pub fn control_mut(&mut self) -> &mut ControlSession {
        &mut self.control
    }

    /// Runs `f` with the control session and the live project — the
    /// borrow-safe bridge for session ops that must read the project
    /// (target existence, capabilities, scope resolution) while
    /// mutating session state.
    pub fn control_with<R>(&mut self, f: impl FnOnce(&mut ControlSession, &Project) -> R) -> R {
        f(&mut self.control, self.controller.live())
    }

    /// Ends a manual gesture on `target`. `Off` mode returns
    /// `BaseEdit` and applies `SetParameterBase` — one undoable edit;
    /// every other outcome touches session state only.
    ///
    /// # Errors
    /// [`Error::Validation`] on no active gesture; controller errors
    /// for the `Off`-mode base apply.
    pub fn control_gesture_end(&mut self, target: ParameterTargetId) -> Result<GestureEnd, Error> {
        let end = self.control_with(|c, p| c.gesture_end(p, target))?;
        self.commit_gesture_end(target, end)
    }

    /// Releases an exact external controller gesture through the same
    /// project commit bridge as a UI gesture. No final point is invented.
    ///
    /// # Errors
    /// Retired owner, failed recording write or failed project base edit.
    pub fn control_controller_gesture_end(
        &mut self,
        lease: &crate::control::ControllerGestureLease,
    ) -> Result<GestureEnd, crate::control::ControllerGestureError> {
        let target = lease.target();
        let preserve_stopped_off = self.control.playback().status
            == crate::control::PlaybackStatus::Stopped
            && self.control.recording().is_none()
            && self.control.mode(target) == crate::control::AutomationMode::Off
            && self
                .project()
                .control
                .targets
                .get(&target)
                .is_some_and(|row| {
                    !matches!(row.owner, synvelis_project::ControlOwner::Processor(_))
                        && row.capability.is_none()
                });
        let end = self.control_with(|c, p| c.end_owned_controller_gesture(p, lease))?;
        if preserve_stopped_off && let GestureEnd::BaseEdit { value } = end {
            self.apply_internal(
                ProjectOp::SetParameterBase { target, value },
                self.revision(),
            )?;
            self.control
                .note_stopped_controller_base_applied(self.controller.live(), target);
            return Ok(end);
        }
        self.commit_gesture_end(target, end).map_err(Into::into)
    }

    fn commit_gesture_end(
        &mut self,
        target: ParameterTargetId,
        end: GestureEnd,
    ) -> Result<GestureEnd, Error> {
        if let GestureEnd::BaseEdit { value } = end {
            let rev = self.revision();
            self.apply(ProjectOp::SetParameterBase { target, value }, rev)?;
        }
        Ok(end)
    }

    /// Opts into retaining wrapped automation passes without writing
    /// active project automation. Playback and recording arm stay as-is.
    ///
    /// # Errors
    /// Returns a typed refusal if capture cannot start on the current
    /// rolling loop, or if a collection/pending transaction already exists.
    pub fn control_begin_automation_takes(
        &mut self,
        limits: crate::control::takes::AutomationTakeLimits,
    ) -> Result<(), crate::control::takes::AutomationTakeError> {
        self.control.begin_automation_takes(
            self.controller.live(),
            self.controller.live_revision(),
            limits,
        )
    }

    /// Explicitly moves the named sealed pass into the session collection.
    /// Does not apply or re-arm recording.
    ///
    /// # Errors
    /// Returns a typed refusal on stale identity, invalid seal, delivery
    /// loss, context drift, or capacity. No refusal consumes the pass.
    pub fn control_retain_automation_take(
        &mut self,
        id: crate::control::RecordingTransactionId,
    ) -> Result<(), crate::control::takes::AutomationTakeError> {
        self.control.retain_automation_take(
            self.controller.live(),
            self.controller.live_revision(),
            id,
        )
    }

    /// Previews one selected retained automation take. Does not write, rebase,
    /// or arm recording. Replaces any previous preview.
    ///
    /// # Errors
    /// Returns a typed refusal for a stale, busy, incomplete, or unsupported candidate.
    pub fn control_prepare_selected_automation_merge(
        &mut self,
    ) -> Result<PreparedAutomationMerge, AutomationMergeError> {
        let revision = self.revision();
        self.control
            .prepare_automation_merge(self.controller.live(), revision, None)
    }

    /// Previews a comp of the selected pass and an explicitly named companion.
    /// Both may supply multiple complete recorded intervals on the same lane
    /// and target. The combined half-open intervals must not overlap; gaps are
    /// not written. All writes are ordered by time, independent of pass selection.
    /// Passes are kept and no project edit occurs until explicit confirmation.
    ///
    /// # Errors
    /// Refuses an unsuitable pair, stale context or any single-take refusal.
    pub fn control_prepare_disjoint_automation_comp(
        &mut self,
        companion: RecordingTransactionId,
    ) -> Result<PreparedAutomationMerge, AutomationMergeError> {
        let revision = self.revision();
        self.control
            .prepare_automation_merge(self.controller.live(), revision, Some(companion))
    }

    /// Explicitly confirms this exact preview as one project edit and one Undo.
    /// The original recorded takes are not consumed.
    ///
    /// # Errors
    /// Rejects a retired/foreign approval, changed capture context, active
    /// recording, or any controller refusal. No failed confirmation writes.
    pub fn control_confirm_selected_automation_merge(
        &mut self,
        candidate: &PreparedAutomationMerge,
    ) -> Result<AutomationMergeReceipt, AutomationMergeError> {
        let revision = self.revision();
        let op = self.control.take_automation_merge(
            self.controller.live(),
            revision,
            candidate.approval(),
        )?;
        let preview = candidate.preview();
        let revision = self
            .apply(op, preview.revision)
            .map_err(AutomationMergeError::Rejected)?;
        Ok(AutomationMergeReceipt {
            take: preview.take,
            pass: preview.pass,
            companion: preview.companion,
            revision,
        })
    }

    /// Declines only the matching preview. The retained take and project stay intact.
    pub fn control_cancel_selected_automation_merge(
        &mut self,
        candidate: &PreparedAutomationMerge,
    ) -> bool {
        self.control.cancel_automation_merge(candidate.approval())
    }

    /// Previews three or more explicitly named retained passes (at most 64).
    /// Include the current selected take in the list. All complete spans must
    /// target one lane and have non-overlapping half-open ranges. A preview
    /// replaces any prior legacy merge or multi-pass preview without editing.
    ///
    /// # Errors
    /// Rejects missing/duplicate/foreign identities, incompatible intervals,
    /// stale context, busy transport or any single-take refusal.
    pub fn control_prepare_disjoint_automation_comp_many(
        &mut self,
        takes: &[RecordingTransactionId],
    ) -> Result<PreparedAutomationComp, AutomationMergeError> {
        let revision = self.revision();
        self.control
            .prepare_automation_comp(self.controller.live(), revision, takes)
    }

    /// Applies the exact approved multi-pass preview in one revision and one
    /// Undo step. Raw takes remain intact and are not made persistent.
    ///
    /// # Errors
    /// Refuses retired/foreign approval, context drift, activity or a
    /// controller error. A failed confirmation does not write any spans.
    pub fn control_confirm_disjoint_automation_comp_many(
        &mut self,
        candidate: &PreparedAutomationComp,
    ) -> Result<AutomationCompReceipt, AutomationMergeError> {
        let revision = self.revision();
        let op = self.control.take_automation_merge(
            self.controller.live(),
            revision,
            candidate.approval(),
        )?;
        let preview = candidate.preview();
        let revision = self
            .apply(op, preview.revision)
            .map_err(AutomationMergeError::Rejected)?;
        Ok(AutomationCompReceipt {
            takes: preview.takes.clone(),
            revision,
        })
    }

    /// Declines only this current multi-pass approval, without project edits.
    pub fn control_cancel_disjoint_automation_comp_many(
        &mut self,
        candidate: &PreparedAutomationComp,
    ) -> bool {
        self.control.cancel_automation_merge(candidate.approval())
    }

    /// Explicitly confirms a non-destructive bake via the ordinary single
    /// writer. The raw automation and original source/assignment stay authored.
    ///
    /// # Errors
    /// Foreign or stale approval, a pending recording, or a controller refusal
    /// leaves the active Project and Undo unchanged.
    pub fn control_confirm_bake(
        &mut self,
        prepared: synvelis_project::control::bake::PreparedBake,
    ) -> Result<
        synvelis_project::control::bake::BakeApplyReceipt,
        synvelis_project::control::bake::BakeApplyError,
    > {
        use synvelis_project::control::bake::{BakeApplyError, BakeApplyReceipt};
        if self.control.recording().is_some() {
            return Err(BakeApplyError::Busy);
        }
        let intent = *prepared.preview().intent();
        let range = prepared.baked().region().range;
        let sample_rate = prepared.baked().sample_rate();
        let point_count = prepared.baked().region().points.len();
        let command = prepared.into_command(&self.controller)?;
        let revision = self
            .apply(command.op, command.expected_revision)
            .map_err(BakeApplyError::Project)?;
        Ok(BakeApplyReceipt {
            revision,
            target: intent.target,
            assignment: intent.assignment,
            range,
            frames: intent.frames,
            sample_rate,
            point_count,
        })
    }

    /// Commits the open recording transaction as **one undo step**
    /// through the PC-C1 protocol (issue #98):
    /// [`ControlSession::prepare_record_commit`] snapshots the columns
    /// non-destructively and CAS-checks the transaction's fixed
    /// revision, the controller applies the `Composite` against that
    /// expectation, and only a successful apply reaches
    /// [`ControlSession::finish_record_commit`] — the commit consumer.
    /// A conflict or rejection leaves every recorded point in place.
    ///
    /// The internal apply deliberately bypasses
    /// [`ControlSession::note_project_changed`] — a transaction's own
    /// commit is not a foreign project change.
    ///
    /// # Errors
    /// [`RecordCommitError::NoTransaction`]/`Conflict`/`Invalid` from
    /// prepare, or `Rejected` carrying the controller error — the
    /// transaction always retains its columns.
    pub fn control_record_commit(&mut self) -> Result<RecordingOutcome, RecordCommitError> {
        let current = self.revision();
        let prepared = self.control_with(|c, p| c.prepare_record_commit(p, current))?;
        let applied = match prepared.op.clone() {
            Some(op) => match self.apply_internal(op, prepared.expected_revision) {
                Ok(rev) => Some(rev),
                Err(reason) => {
                    self.control.note_commit_rejected(prepared.id);
                    return Err(RecordCommitError::Rejected { reason });
                }
            },
            None => None,
        };
        self.control.finish_record_commit(&prepared, applied)
    }

    /// Commits an already-prepared recording transaction — the
    /// idempotent path for a delayed/duplicate ACK or an explicit
    /// retry after a rejection. Same id + fingerprint is
    /// `AlreadyApplied`; same id + different fingerprint is
    /// `IntegrityConflict`; an unknown id is `UnknownTransaction`.
    ///
    /// # Errors
    /// [`RecordCommitError::AlreadyApplied`]/`IntegrityConflict`/
    /// `UnknownTransaction`/`NoTransaction`, or `Rejected` carrying
    /// the controller error.
    pub fn control_record_finish(
        &mut self,
        prepared: &PreparedRecordingCommit,
    ) -> Result<RecordingOutcome, RecordCommitError> {
        // Identity first: a duplicate receipt, a payload mismatch or
        // an unknown id must never reach the apply — the project must
        // not move for a transaction that is not the open one.
        self.control.preflight_record_finish(prepared)?;
        let applied = match prepared.op.clone() {
            Some(op) => match self.apply_internal(op, prepared.expected_revision) {
                Ok(rev) => Some(rev),
                Err(reason) => {
                    self.control.note_commit_rejected(prepared.id);
                    return Err(RecordCommitError::Rejected { reason });
                }
            },
            None => None,
        };
        self.control.finish_record_commit(prepared, applied)
    }

    /// The user-requested rebase report for the open transaction —
    /// never an automatic merge.
    ///
    /// # Errors
    /// [`RecordCommitError::NoTransaction`].
    pub fn control_record_rebase_preview(
        &self,
    ) -> Result<crate::control::RebasePreview, RecordCommitError> {
        self.control
            .rebase_preview(self.controller.live(), self.revision())
    }

    /// Explicit approval of a rebase inspected through
    /// [`ProjectSession::control_record_rebase_preview`]: re-pins the
    /// fixed revision to the live one and returns the transaction to
    /// pending. The write gate stays exactly as sealed.
    ///
    /// # Errors
    /// [`RecordCommitError::NoTransaction`]/`UnknownTransaction`.
    pub fn control_record_approve_rebase(
        &mut self,
        id: RecordingTransactionId,
    ) -> Result<(), RecordCommitError> {
        self.control.approve_rebase(id, self.revision())
    }

    /// Aborts the open recording transaction — nothing is applied.
    pub fn control_record_abort(&mut self) {
        self.control.record_abort();
    }

    /// The live project.
    #[must_use]
    pub fn project(&self) -> &Project {
        self.controller.live()
    }

    /// The live revision.
    #[must_use]
    pub fn revision(&self) -> ProjectRevision {
        self.controller.live_revision()
    }

    /// Additive read surface for live undo/history provenance.
    ///
    /// This metadata is manifest/save correlation evidence only. It is
    /// not a runtime restoration receipt and does not change undo/redo's
    /// existing boolean result contract.
    #[must_use]
    pub const fn live_content_provenance(&self) -> &HistoryContentProvenance {
        self.controller.live_content_provenance()
    }

    /// Provenance for undo/redo history states in the same order as the
    /// controller's existing history-state iterator.
    pub fn history_content_provenance(&self) -> impl Iterator<Item = &HistoryContentProvenance> {
        self.controller.history_content_provenance()
    }

    /// Applies `op` through the controller (validation + revision
    /// check + atomic apply), notifies the engine port of the new
    /// committed revision, then notifies the control session: a
    /// successful apply is a foreign project change that seals an
    /// open recording transaction's write gate.
    ///
    /// Generic over the operation type: the workspace command layer
    /// produces `ProjectOp`, and any other domain op that satisfies
    /// the project's `Operation` contract — `CompOp`, `SynvelisOp` —
    /// reaches the controller through the same surface.
    ///
    /// # Errors
    /// [`Error::StaleRevision`]/validation errors from the controller —
    /// project unchanged.
    pub fn apply<O: Operation>(
        &mut self,
        op: O,
        expected_revision: ProjectRevision,
    ) -> Result<ProjectRevision, Error> {
        let revision = self.apply_internal(op, expected_revision)?;
        self.control.note_project_changed(self.controller.live());
        Ok(revision)
    }

    /// Applies an approved merge resolution through this session's single
    /// writer and notifies the engine/control boundary only when the live
    /// revision actually advances through a committed project apply.
    ///
    /// `apply_resolution` owns the digest verification, revision CAS,
    /// rollback, journal, Undo, and idempotent replay contract. This seam
    /// adds the session notification contract without weakening it: a
    /// replayed receipt, `NoChange`, cancellation, rollback,
    /// `JournalIndeterminate`, or any other result that does not move the
    /// live revision in this call does not notify. `CommittedPending`
    /// means that the project apply did commit before the terminal journal
    /// write failed, so the committed revision is published once here;
    /// its later journal recovery replays without moving the revision and
    /// therefore does not notify again.
    ///
    /// This operation is non-RT. No project, session, journal, or merge
    /// state is exposed to an RT thread by this seam.
    pub fn apply_merge_resolution(
        &mut self,
        intent: &ResolveIntent,
        services: &ResolveServices<'_>,
        journal: &mut dyn ApplyJournal,
        cancel: &SnapshotCancel,
    ) -> ResolveReceipt {
        let revision_before = self.revision();
        let receipt = apply_resolution(&mut self.controller, intent, services, journal, cancel);
        if self.revision() != revision_before
            && matches!(
                receipt.outcome,
                ResolveOutcome::Applied | ResolveOutcome::CommittedPending
            )
        {
            self.notify_committed_change();
        }
        receipt
    }

    /// The controller apply + engine notification without the
    /// foreign-change notification — used internally by the
    /// recording-commit path, whose transaction consumes its own
    /// revision advance and must never seal itself.
    fn apply_internal<O: Operation>(
        &mut self,
        op: O,
        expected_revision: ProjectRevision,
    ) -> Result<ProjectRevision, Error> {
        let revision = self.controller.apply(Command {
            expected_revision,
            op,
        })?;
        self.notify_engine_revision(revision);
        Ok(revision)
    }

    fn notify_engine_revision(&mut self, revision: ProjectRevision) {
        self.engine.on_project_revision_for_owner(
            self.controller.live(),
            revision,
            &self.controller.baseline_identity(),
        );
    }

    /// The Project half of a reserved, non-RT preset graph publication.
    /// This intentionally does not notify the ordinary engine port: the
    /// caller is publishing the already qualified prepared generation.
    ///
    /// # Errors
    /// Stale domain/CAS preparation; no Project/history mutation.
    pub fn commit_prepared_preset_state(
        &mut self,
        prepared: synvelis_project::preset_state::PreparedPresetStateChange,
        store: &dyn synvelis_project::plugin_state::PluginStateStore,
    ) -> Result<ProjectRevision, Error> {
        self.controller
            .commit_prepared_preset_state(prepared, store)
    }

    /// The Project half of a reserved, non-RT preset history publication.
    ///
    /// # Errors
    /// Stale domain/history/CAS preparation; no Project/history mutation.
    pub fn commit_prepared_preset_history(
        &mut self,
        prepared: synvelis_project::controller::PreparedPresetHistoryStep,
        store: &dyn synvelis_project::plugin_state::PluginStateStore,
    ) -> Result<ProjectRevision, Error> {
        self.controller
            .commit_prepared_preset_history(prepared, store)
    }

    /// Notify control-session observers after the transactional prepared
    /// graph has successfully published. Do not request a second rebuild.
    pub fn notify_preset_publication(&mut self) {
        self.control.note_project_changed(self.controller.live());
    }

    /// Notifies the engine port and control session that the project
    /// advanced *outside* [`Self::apply`]/undo/redo — for mutation
    /// paths that must commit through [`Self::controller_mut`]
    /// directly because the commit is composed inside a domain
    /// pipeline the session cannot express as one `Operation`
    /// (verified library import via `synvelis_library::import_verified`,
    /// ALIB-UX-H synvelis#89). Callers invoke this only when the live
    /// revision actually advanced; an idempotent replay that commits
    /// nothing must not notify.
    pub fn notify_committed_change(&mut self) {
        let revision = self.controller.live_revision();
        self.notify_engine_revision(revision);
        self.control.note_project_changed(self.controller.live());
    }

    /// Lend this session's writer to the gate for one already approved
    /// and accepted review. This non-RT path cannot grant approval.
    ///
    /// # Errors
    /// Missing review receipt, wrong owner, or a commit-gate refusal.
    #[allow(clippy::result_large_err)]
    pub fn commit_gateway_review<F: CommitFence>(
        &mut self,
        gate: &CommitGate<F, ProjectBaselineIdentity>,
        surface: &ApprovalSurface,
        operation: OperationId,
    ) -> Result<CommitReceipt, ErrorEnvelope> {
        let reviewed = surface.approval_for(gate)?;
        self.with_gateway_writer(|writer| gate.commit_review(writer, operation, reviewed))
    }

    /// Undo only the named, still-current review through the same gate.
    ///
    /// # Errors
    /// History preflight failure or the gate's authority, tip or journal error.
    #[allow(clippy::result_large_err)]
    pub fn undo_gateway_review<F: CommitFence>(
        &mut self,
        gate: &CommitGate<F, ProjectBaselineIdentity>,
        surface: &ApprovalSurface,
        caller: &CallerIdentity,
        operation: OperationId,
    ) -> Result<bool, ErrorEnvelope> {
        let reviewed = surface.approval_for(gate)?;
        self.preflight_undo()
            .map_err(|error| GatewayError::Internal {
                reason: format!("history preflight failed: {error}"),
            })?;
        self.with_gateway_writer(|writer| {
            gate.undo_review(writer, caller, operation, &reviewed.proposal)
        })
    }

    #[allow(clippy::result_large_err)] // Preserves the gate's typed failure.
    pub(crate) fn step_note_history(
        &mut self,
        review: &mut synvelis_gateway::commit::LocalReview,
        step: ReviewStep,
    ) -> Result<bool, ErrorEnvelope> {
        match step {
            ReviewStep::Undo(_) => self.preflight_undo(),
            ReviewStep::Redo => self.preflight_redo(),
        }
        .map_err(|error| GatewayError::Internal {
            reason: format!("history preflight failed: {error}"),
        })?;
        self.with_gateway_writer(|writer| match step {
            ReviewStep::Undo(operation) => review.undo(writer, operation),
            ReviewStep::Redo => review.redo(writer),
        })
    }

    fn with_gateway_writer<R>(&mut self, run: impl FnOnce(&mut ProjectController) -> R) -> R {
        let before = self.revision();
        let result = run(&mut self.controller);
        // A replay returns the original receipt without a new edit. A
        // journal error can instead follow a real change to live content.
        if self.revision() != before {
            self.notify_committed_change();
        }
        result
    }

    /// Capture an owned native picture-cut request without reading media.
    /// Run it on a non-RT worker, then admit its result against the current
    /// controller and seek epoch before presenting the review.
    ///
    /// # Errors
    /// No verified single-CFR picture basis or invalid review settings.
    pub fn prepare_native_picture_cuts(
        &self,
        source: synvelis_project::SourceId,
        epoch: u64,
        rate: u32,
        threshold: crate::picture_cuts::CutThreshold,
    ) -> Result<crate::picture_cuts::NativeCutRequest, crate::picture_cuts::CutError> {
        crate::picture_cuts::NativeCutRequest::prepare(
            &self.controller,
            source,
            epoch,
            rate,
            threshold,
        )
    }

    /// Executes the existing picture review's single-writer Cue command,
    /// then notifies engine/control only after a successful commit.
    /// Refused selections never retire the live control basis.
    ///
    /// # Errors
    /// Stale review, invalid selection, or rejected Cue transaction.
    pub fn accept_picture_cut_candidates(
        &mut self,
        review: &crate::picture_cuts::CutReview,
        epoch: u64,
        keys: &[crate::picture_cuts::CutCandidateKey],
    ) -> Result<ProjectRevision, crate::picture_cuts::CutError> {
        let revision = review.accept_candidates(&mut self.controller, epoch, keys)?;
        self.notify_committed_change();
        Ok(revision)
    }

    /// Sets transport rolling/stopped. Never touches the project.
    pub fn set_playing(&mut self, playing: bool) {
        self.transport.playing = playing;
        if !playing && self.control.playback().status == crate::control::PlaybackStatus::Stopped {
            self.engine.on_transport_stopped();
        }
    }

    fn preflight_undo(&self) -> Result<(), Error> {
        if let Some(candidate) = self.controller.undo_candidate() {
            self.engine
                .preflight_frozen_history(self.controller.live(), candidate)?;
        }
        Ok(())
    }

    fn preflight_redo(&self) -> Result<(), Error> {
        if let Some(candidate) = self.controller.redo_candidate() {
            self.engine
                .preflight_frozen_history(self.controller.live(), candidate)?;
        }
        Ok(())
    }

    /// Undoes the last project command and notifies the engine port —
    /// the project changed, so the engine must rebuild. A successful
    /// undo is a foreign project change: it seals an open recording
    /// transaction's write gate.
    ///
    /// # Errors
    /// Propagates controller errors (none in practice).
    pub fn undo(&mut self) -> Result<bool, Error> {
        self.preflight_undo()?;
        if self.controller.undo()? {
            let revision = self.controller.live_revision();
            self.notify_engine_revision(revision);
            self.control.note_project_changed(self.controller.live());
            return Ok(true);
        }
        Ok(false)
    }

    /// Redoes the last undone command and notifies the engine port —
    /// a foreign project change that seals an open recording
    /// transaction's write gate.
    ///
    /// # Errors
    /// Propagates controller errors (none in practice).
    pub fn redo(&mut self) -> Result<bool, Error> {
        self.preflight_redo()?;
        if self.controller.redo()? {
            let revision = self.controller.live_revision();
            self.notify_engine_revision(revision);
            self.control.note_project_changed(self.controller.live());
            return Ok(true);
        }
        Ok(false)
    }
}

//! Session-owned merge resolution seam contract tests.

#[path = "../../synvelis-project/tests/fixtures/vcs-w06/mod.rs"]
mod fixture;

use fixture::{BASS, PinnedPlan, Temp, capture, trio, writer};
use serde_json::json;
use synvelis_project::diff::ComparisonDomain::Arrangement;
use synvelis_project::merge::{
    ConflictSelection, ResolveOutcome, ResolveServices, apply_resolution,
};
use synvelis_project::{
    ApplyJournal, ApplyJournalError, ApplyJournalRecord, ApplyJournalState, CounterIdGenerator,
    DirectoryApplyJournal, InMemoryApplyJournal, Project, ProjectController, ProjectRevision,
    SnapshotCancel,
};
use synvelis_workspace::ProjectSession;

fn services(plans: &PinnedPlan) -> ResolveServices<'_> {
    ResolveServices {
        plans,
        assets: None,
    }
}

fn session(project: &Project) -> ProjectSession {
    ProjectSession::new(writer(project))
}

struct CancelOnPending<'a> {
    inner: InMemoryApplyJournal,
    cancel: &'a SnapshotCancel,
}

impl ApplyJournal for CancelOnPending<'_> {
    fn load(&mut self, key: &str) -> Result<Option<ApplyJournalRecord>, ApplyJournalError> {
        self.inner.load(key)
    }

    fn store(&mut self, record: ApplyJournalRecord) -> Result<(), ApplyJournalError> {
        let pending = matches!(record.state, ApplyJournalState::Pending);
        self.inner.store(record)?;
        if pending {
            self.cancel.cancel();
        }
        Ok(())
    }
}

struct TerminalFailJournal {
    inner: InMemoryApplyJournal,
    fail_applied_once: bool,
}

impl TerminalFailJournal {
    fn failing_once() -> Self {
        Self {
            inner: InMemoryApplyJournal::new(),
            fail_applied_once: true,
        }
    }
}

impl ApplyJournal for TerminalFailJournal {
    fn load(&mut self, key: &str) -> Result<Option<ApplyJournalRecord>, ApplyJournalError> {
        self.inner.load(key)
    }

    fn store(&mut self, record: ApplyJournalRecord) -> Result<(), ApplyJournalError> {
        if self.fail_applied_once && matches!(record.state, ApplyJournalState::Applied(_)) {
            self.fail_applied_once = false;
            return Err(ApplyJournalError::Io("injected terminal failure".into()));
        }
        self.inner.store(record)
    }
}

#[test]
fn vcsw_session_merge_success_notifies_once_and_preserves_single_undo() {
    let [base, ours, theirs] = trio();
    let plans = PinnedPlan::new([&base, &ours, &theirs].map(capture), &[Arrangement]);
    let intent = plans.intent(ConflictSelection::Theirs).unwrap();
    let mut session = session(&ours);
    let temp = Temp::new();
    let mut journal = DirectoryApplyJournal::new(temp.0.join("journal"));
    let receipt = session.apply_merge_resolution(
        &intent,
        &services(&plans),
        &mut journal,
        &SnapshotCancel::new(),
    );

    assert_eq!(receipt.outcome, ResolveOutcome::Applied);
    assert_eq!(receipt.before_revision, ProjectRevision(0));
    assert_eq!(receipt.after_revision, ProjectRevision(1));
    assert_eq!(session.revision(), ProjectRevision(1));
    assert_eq!(session.project(), &theirs);
    assert_eq!(session.engine().graph_builds(), 1);
    assert_eq!(session.engine().last_built_revision(), ProjectRevision(1));
    let key = receipt.journal_id.as_deref().unwrap();
    let record = journal.load(key).unwrap().unwrap();
    let ApplyJournalState::Applied(applied) = record.state else {
        panic!("successful resolution must reach a terminal applied journal record");
    };
    assert_eq!(applied.before_revision, ProjectRevision(0));
    assert_eq!(applied.after_revision, ProjectRevision(1));
    assert!(applied.effects.live_applied);
    assert!(applied.effects.single_undo_step);

    let replay = session.apply_merge_resolution(
        &intent,
        &services(&plans),
        &mut journal,
        &SnapshotCancel::new(),
    );
    assert_eq!(replay, receipt);
    assert_eq!(session.revision(), ProjectRevision(1));
    assert_eq!(session.engine().graph_builds(), 1);

    assert!(session.undo().unwrap());
    assert_eq!(session.project(), &ours);
    assert_eq!(session.revision(), ProjectRevision(2));
    assert_eq!(session.engine().graph_builds(), 2);
    assert!(!session.undo().unwrap());
}

#[test]
fn vcsw_session_merge_pre_cancel_never_writes_or_notifies() {
    let [base, ours, theirs] = trio();
    let plans = PinnedPlan::new([&base, &ours, &theirs].map(capture), &[Arrangement]);
    let intent = plans.intent(ConflictSelection::Theirs).unwrap();
    let mut session = session(&ours);
    let mut journal = InMemoryApplyJournal::new();
    let cancel = SnapshotCancel::new();
    cancel.cancel();
    let receipt = session.apply_merge_resolution(&intent, &services(&plans), &mut journal, &cancel);

    assert_eq!(receipt.outcome, ResolveOutcome::Cancelled);
    assert_eq!(receipt.journal_id, None);
    assert_eq!(session.revision(), ProjectRevision(0));
    assert_eq!(session.project(), &ours);
    assert_eq!(session.engine().graph_builds(), 0);
    assert!(!session.undo().unwrap());
}

#[test]
fn vcsw_session_merge_cancel_after_pending_records_failure_without_notification() {
    let [base, ours, theirs] = trio();
    let plans = PinnedPlan::new([&base, &ours, &theirs].map(capture), &[Arrangement]);
    let intent = plans.intent(ConflictSelection::Theirs).unwrap();
    let mut session = session(&ours);
    let cancel = SnapshotCancel::new();
    let mut journal = CancelOnPending {
        inner: InMemoryApplyJournal::new(),
        cancel: &cancel,
    };
    let receipt = session.apply_merge_resolution(&intent, &services(&plans), &mut journal, &cancel);

    assert_eq!(receipt.outcome, ResolveOutcome::Cancelled);
    assert_eq!(session.revision(), ProjectRevision(0));
    assert_eq!(session.project(), &ours);
    assert_eq!(session.engine().graph_builds(), 0);
    assert!(!session.undo().unwrap());
    let record = journal
        .load(receipt.journal_id.as_deref().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(
        record.state,
        ApplyJournalState::Failed {
            detail: "cancelled".into()
        }
    );
}

#[test]
fn vcsw_session_merge_apply_failure_rolls_back_without_notification() {
    let [base, ours, theirs] = trio();
    let plans = PinnedPlan::new([&base, &ours, &theirs].map(capture), &[Arrangement]);
    let intent = plans
        .intent(ConflictSelection::Manual(
            [("name".into(), json!(43))].into(),
        ))
        .unwrap();
    let mut session = session(&ours);
    let mut journal = InMemoryApplyJournal::new();
    let receipt = session.apply_merge_resolution(
        &intent,
        &services(&plans),
        &mut journal,
        &SnapshotCancel::new(),
    );

    assert_eq!(
        receipt.outcome,
        ResolveOutcome::Failed { rolled_back: true }
    );
    assert_eq!(session.revision(), ProjectRevision(0));
    assert_eq!(session.project(), &ours);
    assert_eq!(session.engine().graph_builds(), 0);
    assert!(!session.undo().unwrap());
    let record = journal
        .load(receipt.journal_id.as_deref().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(
        record.state,
        ApplyJournalState::Failed {
            detail: "rolled-back".into()
        }
    );
}

#[test]
fn vcsw_session_merge_no_change_never_notifies_or_creates_undo() {
    let [base, ours, mut theirs] = trio();
    theirs.tracks.get_mut(&BASS).unwrap().name = "bass".into();
    let plans = PinnedPlan::new([&base, &ours, &theirs].map(capture), &[Arrangement]);
    let intent = plans.intent(ConflictSelection::Ours).unwrap();
    let mut session = session(&ours);
    let mut journal = InMemoryApplyJournal::new();
    let receipt = session.apply_merge_resolution(
        &intent,
        &services(&plans),
        &mut journal,
        &SnapshotCancel::new(),
    );

    assert_eq!(receipt.outcome, ResolveOutcome::NoChange);
    assert_eq!(receipt.before_revision, ProjectRevision(0));
    assert_eq!(receipt.after_revision, ProjectRevision(0));
    assert_eq!(session.revision(), ProjectRevision(0));
    assert_eq!(session.project(), &ours);
    assert_eq!(session.engine().graph_builds(), 0);
    assert!(!session.undo().unwrap());
    let record = journal
        .load(receipt.journal_id.as_deref().unwrap())
        .unwrap()
        .unwrap();
    let ApplyJournalState::Applied(applied) = record.state else {
        panic!("no-change resolution must still close its journal record");
    };
    assert!(!applied.effects.live_applied);
    assert!(!applied.effects.single_undo_step);

    let replay = session.apply_merge_resolution(
        &intent,
        &services(&plans),
        &mut journal,
        &SnapshotCancel::new(),
    );
    assert_eq!(replay, receipt);
    assert_eq!(session.engine().graph_builds(), 0);
}

#[test]
fn vcsw_session_merge_committed_pending_publishes_once_and_recovery_replays() {
    let [base, ours, theirs] = trio();
    let plans = PinnedPlan::new([&base, &ours, &theirs].map(capture), &[Arrangement]);
    let intent = plans.intent(ConflictSelection::Theirs).unwrap();
    let mut session = session(&ours);
    let mut journal = TerminalFailJournal::failing_once();
    let pending = session.apply_merge_resolution(
        &intent,
        &services(&plans),
        &mut journal,
        &SnapshotCancel::new(),
    );

    assert_eq!(pending.outcome, ResolveOutcome::CommittedPending);
    assert_eq!(session.revision(), ProjectRevision(1));
    assert_eq!(session.project(), &theirs);
    assert_eq!(session.engine().graph_builds(), 1);
    assert_eq!(session.engine().last_built_revision(), ProjectRevision(1));
    let key = pending.journal_id.as_deref().unwrap();
    assert!(matches!(
        journal.load(key).unwrap().unwrap().state,
        ApplyJournalState::Pending
    ));

    let recovered = session.apply_merge_resolution(
        &intent,
        &services(&plans),
        &mut journal,
        &SnapshotCancel::new(),
    );
    assert_eq!(recovered.outcome, ResolveOutcome::Applied);
    assert_eq!(recovered.before_revision, ProjectRevision(0));
    assert_eq!(recovered.after_revision, ProjectRevision(1));
    assert_eq!(session.revision(), ProjectRevision(1));
    assert_eq!(session.project(), &theirs);
    assert_eq!(session.engine().graph_builds(), 1);
    assert!(matches!(
        journal.load(key).unwrap().unwrap().state,
        ApplyJournalState::Applied(_)
    ));

    assert!(session.undo().unwrap());
    assert_eq!(session.project(), &ours);
    assert_eq!(session.revision(), ProjectRevision(2));
    assert_eq!(session.engine().graph_builds(), 2);
    assert!(!session.undo().unwrap());
}

#[test]
fn vcsw_session_merge_indeterminate_does_not_notify_or_apply_again() {
    let [base, ours, theirs] = trio();
    let plans = PinnedPlan::new([&base, &ours, &theirs].map(capture), &[Arrangement]);
    let intent = plans.intent(ConflictSelection::Theirs).unwrap();
    let mut journal = TerminalFailJournal::failing_once();
    let mut first = writer(&ours);
    let pending = apply_resolution(
        &mut first,
        &intent,
        &services(&plans),
        &mut journal,
        &SnapshotCancel::new(),
    );
    assert_eq!(pending.outcome, ResolveOutcome::CommittedPending);
    let key = pending.journal_id.as_deref().unwrap().to_owned();
    let pending_record = journal.load(&key).unwrap().unwrap();
    assert!(matches!(pending_record.state, ApplyJournalState::Pending));

    let mut mismatched = theirs;
    mismatched.name = "unrelated edit".into();
    let controller = ProjectController::new_at_revision(
        mismatched.clone(),
        ProjectRevision(1),
        Box::new(CounterIdGenerator::new(mismatched.id_watermark)),
    );
    let mut session = ProjectSession::new(controller);
    let receipt = session.apply_merge_resolution(
        &intent,
        &services(&plans),
        &mut journal,
        &SnapshotCancel::new(),
    );

    assert_eq!(receipt.outcome, ResolveOutcome::JournalIndeterminate);
    assert_eq!(receipt.effects, None);
    assert_eq!(session.revision(), ProjectRevision(1));
    assert_eq!(session.project(), &mismatched);
    assert_eq!(session.engine().graph_builds(), 0);
    assert!(!session.undo().unwrap());
    assert_eq!(journal.load(&key).unwrap().unwrap(), pending_record);
}

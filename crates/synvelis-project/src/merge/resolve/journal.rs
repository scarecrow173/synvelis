use crate::apply::{
    ApplyJournal, ApplyJournalRecord, ApplyJournalState, ApplyOutcome, ApplyReceipt,
};
use crate::{Command, ContentDigest, Error, ProjectController, ProjectRevision, SnapshotCancel};

use super::{
    ResolveIntent, ResolveOutcome, ResolveReceipt, ResolveServices, check_cancel, effects, failed,
    resolve_merge, verify_choices, writes,
};

pub(super) fn apply(
    controller: &mut ProjectController,
    intent: &ResolveIntent,
    services: &ResolveServices<'_>,
    journal: &mut dyn ApplyJournal,
    cancel: &SnapshotCancel,
) -> ResolveReceipt {
    let before = controller.live_revision();
    let mut result = ResolveReceipt {
        journal_id: None,
        before_revision: before,
        after_revision: before,
        outcome: ResolveOutcome::InvalidIntent,
        effects: Some(effects(false)),
        git_head_untouched: true,
    };
    if cancel.is_cancelled() {
        result.outcome = ResolveOutcome::Cancelled;
        return result;
    }
    if intent.approval_ticket.trim().is_empty() {
        return result;
    }
    let Some(bytes) = super::super::budget::resolution_bytes(&(
        "resolve-v1",
        controller.live().project_id,
        intent,
    )) else {
        return result;
    };
    let digest = ContentDigest::sha256(&bytes);
    let key = format!("resolve-{}", digest.to_string().replace(':', ""));
    result.journal_id = Some(key.clone());
    let attempt = Attempt {
        key,
        digest,
        intent,
        services,
        cancel,
    };
    if let Err(outcome) = attempt.run(controller, journal, &mut result) {
        result.outcome = outcome;
        if outcome == ResolveOutcome::JournalIndeterminate {
            result.effects = None;
        }
    }
    result
}

struct Attempt<'a> {
    key: String,
    digest: ContentDigest,
    intent: &'a ResolveIntent,
    services: &'a ResolveServices<'a>,
    cancel: &'a SnapshotCancel,
}

const INTERRUPTED: &str = "interrupted-before-apply";

impl Attempt<'_> {
    fn run(
        &self,
        controller: &mut ProjectController,
        journal: &mut dyn ApplyJournal,
        receipt: &mut ResolveReceipt,
    ) -> Result<(), ResolveOutcome> {
        match self.load(journal)? {
            Some(ApplyJournalState::Applied(recorded)) => return self.replay(&recorded, receipt),
            Some(ApplyJournalState::Pending) => {
                return self.reconcile(controller, journal, receipt);
            }
            Some(ApplyJournalState::Failed { detail }) if detail == INTERRUPTED => {
                return Err(failed());
            }
            _ => {}
        }

        let expected = self.intent.expected_project_revision;
        if controller.live_revision() != expected {
            return Err(ResolveOutcome::RevisionConflict);
        }

        let resolved = resolve_merge(self.services.plans, self.intent.plan_digest, self.cancel)?;
        verify_choices(&resolved, self.intent)?;
        resolved.verify_target(controller.live(), self.intent.expected_target_fingerprint)?;
        let op = writes::plan(
            &resolved,
            controller.live(),
            self.intent,
            self.services.assets,
            self.cancel,
        )?;
        if expected.0 == u64::MAX && !op.is_empty() {
            return Err(failed());
        }
        check_cancel(self.cancel)?;
        self.store(journal, ApplyJournalState::Pending)
            .map_err(|()| ResolveOutcome::JournalUnavailable)?;
        if self.cancel.is_cancelled() {
            let _ = self.record_failure(journal, "cancelled");
            return Err(ResolveOutcome::Cancelled);
        }

        let after = if op.is_empty() {
            expected
        } else {
            match controller.apply(Command {
                expected_revision: expected,
                op,
            }) {
                Ok(after) => after,
                Err(Error::StaleRevision { .. }) => {
                    let _ = self.record_failure(journal, "revision-conflict");
                    return Err(ResolveOutcome::RevisionConflict);
                }
                Err(_) => {
                    let _ = self.record_failure(journal, "rolled-back");
                    return Err(failed());
                }
            }
        };
        self.finish(
            journal,
            receipt,
            expected,
            after,
            resolved.input.ours.identity.digest,
        )
    }

    fn load(
        &self,
        journal: &mut dyn ApplyJournal,
    ) -> Result<Option<ApplyJournalState>, ResolveOutcome> {
        let record = journal
            .load(&self.key)
            .map_err(|_| ResolveOutcome::JournalUnavailable)?;
        if let Some(record) = record {
            if record.key != self.key || record.intent_digest != self.digest {
                return Err(ResolveOutcome::JournalIndeterminate);
            }
            Ok(Some(record.state))
        } else {
            Ok(None)
        }
    }

    fn store(&self, journal: &mut dyn ApplyJournal, state: ApplyJournalState) -> Result<(), ()> {
        journal
            .store(ApplyJournalRecord {
                key: self.key.clone(),
                intent_digest: self.digest,
                state,
            })
            .map_err(|_| ())
    }

    fn record_failure(
        &self,
        journal: &mut dyn ApplyJournal,
        reason: &'static str,
    ) -> Result<(), ()> {
        self.store(
            journal,
            ApplyJournalState::Failed {
                detail: reason.into(),
            },
        )
    }

    fn replay(
        &self,
        stored: &ApplyReceipt,
        receipt: &mut ResolveReceipt,
    ) -> Result<(), ResolveOutcome> {
        let applied = stored.effects.live_applied;
        let expected_after = stored.before_revision.0.checked_add(u64::from(applied));
        if stored.apply_key != self.key
            || stored.intent_digest != self.digest
            || stored.change_set_id != self.intent.plan_digest
            || stored.before_revision != self.intent.expected_project_revision
            || Some(stored.after_revision.0) != expected_after
            || stored.effects != effects(applied)
        {
            return Err(ResolveOutcome::JournalIndeterminate);
        }
        receipt.before_revision = stored.before_revision;
        receipt.after_revision = stored.after_revision;
        receipt.effects = Some(stored.effects.clone());
        receipt.outcome = if applied {
            ResolveOutcome::Applied
        } else {
            ResolveOutcome::NoChange
        };
        Ok(())
    }

    fn reconcile(
        &self,
        controller: &ProjectController,
        journal: &mut dyn ApplyJournal,
        receipt: &mut ResolveReceipt,
    ) -> Result<(), ResolveOutcome> {
        let unknown = ResolveOutcome::JournalIndeterminate;
        let expected = self.intent.expected_project_revision;
        let actual = controller.live_revision();
        if actual != expected && expected.0.checked_add(1) != Some(actual.0) {
            return Err(unknown);
        }
        let resolved = resolve_merge(self.services.plans, self.intent.plan_digest, self.cancel)
            .map_err(|outcome| {
                if outcome == ResolveOutcome::Cancelled {
                    outcome
                } else {
                    unknown
                }
            })?;
        verify_choices(&resolved, self.intent).map_err(|_| unknown)?;
        let ours = resolved.input.ours.projection.project();
        let before = if actual == expected {
            ours
        } else {
            controller.history_states().last().unwrap_or(ours)
        };
        resolved
            .verify_target(before, self.intent.expected_target_fingerprint)
            .map_err(|_| unknown)?;
        let op =
            writes::plan(&resolved, before, self.intent, None, self.cancel).map_err(|outcome| {
                if outcome == ResolveOutcome::Cancelled {
                    outcome
                } else {
                    unknown
                }
            })?;
        if actual == expected {
            if before != controller.live() {
                return Err(unknown);
            }
            check_cancel(self.cancel)?;
            if !op.is_empty() {
                self.record_failure(journal, INTERRUPTED)
                    .map_err(|()| ResolveOutcome::JournalUnavailable)?;
                return Err(failed());
            }
        } else {
            if op.is_empty() {
                return Err(unknown);
            }
            // Recovery only stages on a clone. A match on selected fields alone
            // does not prove that the complete resolution reached Live.
            let mut after = before.clone();
            op.stage(&mut after, before.id_watermark, false)
                .map_err(|_| unknown)?;
            if after != *controller.live() {
                return Err(unknown);
            }
            check_cancel(self.cancel)?;
        }
        self.finish(
            journal,
            receipt,
            expected,
            actual,
            resolved.input.ours.identity.digest,
        )
    }

    fn finish(
        &self,
        journal: &mut dyn ApplyJournal,
        receipt: &mut ResolveReceipt,
        before: ProjectRevision,
        after: ProjectRevision,
        ours: ContentDigest,
    ) -> Result<(), ResolveOutcome> {
        let applied = before != after;
        let effects = effects(applied);
        receipt.before_revision = before;
        receipt.after_revision = after;
        receipt.effects = Some(effects.clone());
        // Reuse the existing atomic journal envelope. The `resolve-`
        // namespace maps ChangeSet/after pins to the plan/Ours pins.
        let recorded = ApplyReceipt {
            apply_key: self.key.clone(),
            intent_digest: self.digest,
            change_set_id: self.intent.plan_digest,
            source_snapshot_id: ours,
            applied_change_ids: Vec::new(),
            before_revision: before,
            after_revision: after,
            outcome: ApplyOutcome::Applied,
            effects,
        };
        if self
            .store(journal, ApplyJournalState::Applied(recorded))
            .is_err()
        {
            return Err(if applied {
                ResolveOutcome::CommittedPending
            } else {
                ResolveOutcome::JournalUnavailable
            });
        }
        receipt.outcome = if applied {
            ResolveOutcome::Applied
        } else {
            ResolveOutcome::NoChange
        };
        Ok(())
    }
}

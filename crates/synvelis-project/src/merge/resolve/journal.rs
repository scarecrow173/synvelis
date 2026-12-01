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

impl Attempt<'_> {
    fn run(
        &self,
        controller: &mut ProjectController,
        journal: &mut dyn ApplyJournal,
        receipt: &mut ResolveReceipt,
    ) -> Result<(), ResolveOutcome> {
        let prior = self.load(journal)?;
        if let Some(ApplyJournalState::Applied(recorded)) = prior {
            return self.replay(&recorded, receipt);
        }

        let revision = controller.live_revision();
        let expected = self.intent.expected_project_revision;
        let pending = matches!(prior, Some(ApplyJournalState::Pending));
        if !pending && revision != expected {
            return Err(ResolveOutcome::RevisionConflict);
        }
        if pending && revision != expected {
            let source_digest = self
                .recover(controller, expected, revision)
                .ok_or(ResolveOutcome::JournalIndeterminate)?;
            return self.finish(journal, receipt, expected, revision, source_digest);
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
            self.record_failure(journal, "cancelled");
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
                    self.record_failure(journal, "revision-conflict");
                    return Err(ResolveOutcome::RevisionConflict);
                }
                Err(_) => {
                    self.record_failure(journal, "rolled-back");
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

    fn record_failure(&self, journal: &mut dyn ApplyJournal, reason: &'static str) {
        let _ = self.store(
            journal,
            ApplyJournalState::Failed {
                detail: reason.into(),
            },
        );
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

    fn recover(
        &self,
        controller: &ProjectController,
        expected: ProjectRevision,
        actual: ProjectRevision,
    ) -> Option<ContentDigest> {
        // Compare the entire reconstructed postimage from the last undo
        // snapshot. A target-only match can mistake an unrelated edit,
        // redo or reopened project for this transaction's commit.
        if expected.0.checked_add(1) != Some(actual.0) {
            return None;
        }
        let mut before = controller.history_states().last()?.clone();
        let resolved =
            resolve_merge(self.services.plans, self.intent.plan_digest, self.cancel).ok()?;
        verify_choices(&resolved, self.intent).ok()?;
        resolved
            .verify_target(&before, self.intent.expected_target_fingerprint)
            .ok()?;
        let op = writes::plan(&resolved, &before, self.intent, None, self.cancel).ok()?;
        if op.is_empty() {
            return None;
        }
        let watermark = before.id_watermark;
        op.stage(&mut before, watermark, false).ok()?;
        (before == *controller.live()).then_some(resolved.input.ours.identity.digest)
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

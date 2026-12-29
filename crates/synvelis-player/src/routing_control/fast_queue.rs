//! Accepted control writes stay accountable across surface changes.
//! Only a tick hands discard receipts to the caller, including when the
//! surface has already been revoked or a new generation is still gated.

use super::{
    BatchOutcome, ControlOwner, FastControlDiscard, FastControlDiscardReason, FastControlWrite,
    GenerationSurface, LowerFail, NodeBatch, ProcessorId, Project, RoutingControlDispatch,
    TickReport,
};
use std::{collections::BTreeMap, sync::Arc};

struct QueuedWrite {
    accepted_generation: u64,
    write: FastControlWrite,
}

impl QueuedWrite {
    fn discard(self, generation: u64, reason: FastControlDiscardReason) -> FastControlDiscard {
        FastControlDiscard {
            accepted_generation: self.accepted_generation,
            generation,
            reason,
            write: self.write,
        }
    }
}

/// Batched events are grouped by node, but dispositions must follow
/// admission order, including writes rejected before reaching a node.
pub(super) struct QueueDrain(Vec<(QueuedWrite, Result<ProcessorId, LowerFail>)>);

#[derive(Default)]
pub(super) struct FastControlQueue {
    pending: Vec<QueuedWrite>,
    revoked: Vec<FastControlDiscard>,
}

impl FastControlQueue {
    pub(super) fn len(&self) -> usize {
        self.pending.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    pub(super) fn enqueue(
        &mut self,
        capacity: usize,
        generation: u64,
        write: FastControlWrite,
    ) -> Option<usize> {
        if self.pending.len() + self.revoked.len() >= capacity {
            return None;
        }
        self.pending.push(QueuedWrite {
            accepted_generation: generation,
            write,
        });
        Some(self.len())
    }

    pub(super) fn revoke_plugin(&mut self, generation: u64, reason: &FastControlDiscardReason) {
        self.revoked.extend(
            self.pending
                .drain(..)
                .map(|queued| queued.discard(generation, reason.clone())),
        );
    }

    pub(super) fn revoke_processor(
        &mut self,
        generation: u64,
        project: &Project,
        processor: ProcessorId,
    ) {
        let targets = &project.control.targets;
        let invalidated = self.pending.extract_if(.., |queued| {
            targets
                .get(&queued.write.target)
                .is_none_or(|target| target.owner == ControlOwner::Processor(processor))
        });
        self.revoked.extend(invalidated.map(|queued| {
            let reason = if targets.contains_key(&queued.write.target) {
                FastControlDiscardReason::ParameterAuthorityChanged(processor)
            } else {
                FastControlDiscardReason::UnboundTarget
            };
            queued.discard(generation, reason)
        }));
    }

    pub(super) fn take_revoked(&mut self) -> Vec<FastControlDiscard> {
        std::mem::take(&mut self.revoked)
    }

    pub(super) fn drain(
        &mut self,
        surface: &GenerationSurface,
        project: &Project,
        batches: &mut BTreeMap<ProcessorId, NodeBatch>,
    ) -> QueueDrain {
        QueueDrain(
            self.pending
                .drain(..)
                .map(|queued| {
                    let target =
                        RoutingControlDispatch::lower_for_node(surface, project, &queued.write)
                            .map(|(processor, entry)| {
                                batches.entry(processor).or_default().writes.push(entry);
                                processor
                            });
                    (queued, target)
                })
                .collect(),
        )
    }

    pub(super) fn settle(
        &mut self,
        drain: QueueDrain,
        batches: &BTreeMap<ProcessorId, NodeBatch>,
        report: &mut TickReport,
    ) {
        for (queued, target) in drain.0 {
            let reason = match target {
                Err(LowerFail::Unbound) => FastControlDiscardReason::UnboundTarget,
                Err(LowerFail::Lowering(error)) => FastControlDiscardReason::Lowering(error),
                Ok(processor) => match batches
                    .get(&processor)
                    .and_then(|batch| batch.outcome.as_ref())
                {
                    Some(BatchOutcome::Delivered) => {
                        report.queue_delivered += 1;
                        continue;
                    }
                    Some(BatchOutcome::QueueFull) => {
                        self.pending.push(queued);
                        report.queue_retained += 1;
                        continue;
                    }
                    Some(BatchOutcome::Rejected(error)) => {
                        FastControlDiscardReason::Dispatch(Arc::clone(error))
                    }
                    None => FastControlDiscardReason::UnboundTarget,
                },
            };
            report
                .queue_revoked
                .push(queued.discard(report.generation, reason));
        }
    }
}

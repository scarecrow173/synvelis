//! Per-attachment preset audio evidence. A graph can run during L1 warmup
//! or substitution. Only the node's physical call reports identify what
//! was returned at the output deadline.

use crate::host::PcmHorizon;

use super::{
    NodeStatusSnapshot, NodeSurface, ProcessOutcomeBatch, ProcessOutcomeProvenance,
    ProcessOutcomeReport, ProcessOutcomeSubstitution, ProcessStatus, ProcessorId,
    RoutingControlDispatch,
};

/// Plugin output for one attachment, independent of graph activation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PresetAudioReadiness {
    /// No due plugin output has been observed yet.
    #[default]
    Pending,
    /// The first physical call after the negotiated lookahead returned
    /// this exact, observed, non-error result. Silence may be valid PCM.
    Observed(ProcessOutcomeReport),
    /// The initial stream cannot certify this attachment. Rebuild to retry.
    Failed(PresetOutputFailure),
}

/// Evidence that disqualified the attachment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresetOutputFailure {
    /// A missing, substituted, wrongly timed, rejected or nonzero-tail call.
    Outcome(ProcessOutcomeReport),
    /// At least one process outcome was lost.
    Overflow,
    /// The physical call windows did not cover a continuous stream from zero.
    Discontinuous,
    /// The exact publication's control or latency evidence is unavailable.
    Unavailable,
}

/// One ledger per vended control. Capture and activation consume the same
/// physical history, including calls harvested before the ordinary drain.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct PresetOutcomeLedger {
    pub(super) observed: u64,
    pub(super) latency_warmup: u64,
    pub(super) physical_end: u64,
    pub(super) physical_discontinuous: bool,
    pub(super) horizon: Option<PcmHorizon>,
    pub(super) readiness: PresetAudioReadiness,
}

impl PresetOutcomeLedger {
    fn fail(&mut self, failure: PresetOutputFailure) {
        if !matches!(self.readiness, PresetAudioReadiness::Failed(_)) {
            self.readiness = PresetAudioReadiness::Failed(failure);
        }
    }

    pub(super) fn observe(&mut self, batch: &ProcessOutcomeBatch) {
        if batch.outcome_overflows_before != 0 || batch.outcome_overflows_after != 0 {
            self.fail(PresetOutputFailure::Overflow);
        }
        for outcome in &batch.outcomes {
            let end = outcome.start.checked_add(u64::from(outcome.frames));
            if outcome.start != self.physical_end || outcome.frames == 0 || end.is_none() {
                self.physical_discontinuous = true;
                self.fail(PresetOutputFailure::Discontinuous);
            }
            if let Some(end) = end {
                self.physical_end = end;
            }
            let warmup = match self.horizon {
                Some(PcmHorizon::FrameIndexed { latency_frames }) => outcome.start < latency_frames,
                Some(PcmHorizon::Legacy { lookahead_calls }) => {
                    self.latency_warmup < lookahead_calls
                }
                None => {
                    self.fail(PresetOutputFailure::Unavailable);
                    continue;
                }
            };
            if outcome.result.status == ProcessStatus::Error || outcome.result.tail_frames != 0 {
                self.fail(PresetOutputFailure::Outcome(*outcome));
                continue;
            }
            let counter = match (warmup, outcome.provenance) {
                (false, ProcessOutcomeProvenance::Observed) => {
                    if self.readiness == PresetAudioReadiness::Pending {
                        self.readiness = PresetAudioReadiness::Observed(*outcome);
                    }
                    &mut self.observed
                }
                (
                    true,
                    ProcessOutcomeProvenance::Substituted(
                        ProcessOutcomeSubstitution::LatencyWarmup,
                    ),
                ) if self.observed == 0 => &mut self.latency_warmup,
                _ => {
                    self.fail(PresetOutputFailure::Outcome(*outcome));
                    continue;
                }
            };
            if let Some(next) = counter.checked_add(1) {
                *counter = next;
            } else {
                self.fail(PresetOutputFailure::Overflow);
            }
        }
    }

    pub(super) fn fully_observed(self, status: &NodeStatusSnapshot) -> bool {
        matches!(self.readiness, PresetAudioReadiness::Observed(_))
            && crate::routing_engine::targeted_preset::lossless_node(status)
            && self.observed.checked_add(self.latency_warmup) == Some(status.physical_calls)
    }
}

impl NodeSurface {
    // Keep the actual SDK batch for the public drain. Re-reading it there
    // must not advance the ledger a second time.
    pub(super) fn take_outcomes(&mut self) -> ProcessOutcomeBatch {
        let control = self.dispatch.control();
        let mut batch = control.drain_process_outcomes_with_loss();
        self.preset_outcomes.observe(&batch);
        if let Some(mut held) = self.held_outcomes.take() {
            held.outcomes.append(&mut batch.outcomes);
            held.outcome_overflows_after = held
                .outcome_overflows_after
                .max(batch.outcome_overflows_after);
            held
        } else {
            batch
        }
    }

    fn first_output(&mut self) -> PresetAudioReadiness {
        if self.preset_outcomes.horizon.is_none() {
            return PresetAudioReadiness::Failed(PresetOutputFailure::Unavailable);
        }
        let status = self.dispatch.control().status().snapshot();
        if status.outcome_overflows != 0 {
            self.preset_outcomes.fail(PresetOutputFailure::Overflow);
        }
        // While pending, the entire accepted prefix consists of warmup
        // reports. The count only tells us there is a new report to drain.
        if self.preset_outcomes.readiness == PresetAudioReadiness::Pending
            && status.physical_calls > self.preset_outcomes.latency_warmup
        {
            self.held_outcomes = Some(self.take_outcomes());
        }
        if status.endpoint_errors != 0 {
            self.preset_outcomes.fail(PresetOutputFailure::Unavailable);
        }
        self.preset_outcomes.readiness
    }
}

impl RoutingControlDispatch {
    /// Sample the exact node's audio evidence without consuming the public
    /// process-outcome reports. Non-RT only. A graph-only Active receipt,
    /// including after reopen, does not imply this observation succeeded.
    #[must_use]
    pub fn preset_audio_readiness(
        &mut self,
        generation: u64,
        processor: ProcessorId,
    ) -> Option<PresetAudioReadiness> {
        if let Some(preset) = &self.split_preset
            && preset.generation == generation
            && preset.processor == processor
            && preset.failed()
        {
            return Some(match preset.output.get() {
                failure @ PresetAudioReadiness::Failed(_) => failure,
                _ => PresetAudioReadiness::Failed(PresetOutputFailure::Unavailable),
            });
        }
        let surface = self
            .surface
            .as_mut()
            .filter(|s| s.generation == generation)?;
        let node = surface.nodes.get_mut(&processor)?;
        Some(node.first_output())
    }

    /// Feed the engine before it polls the master. The ordinary report
    /// drain may have already harvested any prefix of this same sequence.
    #[doc(hidden)]
    pub fn sample_preset_output(&mut self, active_generation: u64) {
        let Some(preset) = &self.split_preset else {
            return;
        };
        if preset.generation != active_generation || preset.confirmed() || preset.failed() {
            return;
        }
        let readiness = self
            .surface
            .as_mut()
            .filter(|s| s.generation == active_generation)
            .and_then(|s| s.nodes.get_mut(&preset.processor))
            .and_then(|node| {
                (node.dispatch.control().endpoint_detach_token() == Some(preset.endpoint))
                    .then_some(node)
            })
            .map_or(
                PresetAudioReadiness::Failed(PresetOutputFailure::Unavailable),
                NodeSurface::first_output,
            );
        preset.output.set(readiness);
    }
}

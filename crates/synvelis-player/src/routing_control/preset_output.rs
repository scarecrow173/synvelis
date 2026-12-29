//! Per-attachment preset audio evidence. A graph can run during L1 warmup
//! or substitution. Only the node's physical call reports identify what
//! was returned at the output deadline.

use crate::host::PcmHorizon;
use ruviform_audio_plugin_bridge::REPORT_CHANNEL_CAPACITY;

use super::{
    GenerationSurface, NodeStatusSnapshot, NodeSurface, ProcessOutcomeBatch,
    ProcessOutcomeProvenance, ProcessOutcomeReport, ProcessOutcomeSubstitution, ProcessStatus,
    ProcessorId, RoutingControlDispatch, SplitPreset,
};

/// Plugin output for one attachment, independent of graph activation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PresetAudioReadiness {
    /// No due plugin output has been observed yet.
    #[default]
    Pending,
    /// The first physical call after the negotiated lookahead returned
    /// this exact, observed, non-error result. Later calls can still fail.
    /// Silence may be valid PCM.
    Observed(ProcessOutcomeReport),
    /// This stream cannot certify the attachment. Rebuild to retry.
    Failed(PresetOutputFailure),
}

/// Evidence that disqualified the attachment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresetOutputFailure {
    /// A missing, substituted, wrongly timed, rejected or nonzero-tail call.
    Outcome(ProcessOutcomeReport),
    /// At least one process outcome was lost.
    Overflow,
    /// The public consumer left more than one channel of due reports
    /// in the non-RT monitor. No SDK overflow is implied.
    Undrained,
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

    // PhysicalCall precedes the endpoint call. Use it only as a hint
    // to read the channel. An in-flight call need not have a report yet.
    pub(super) fn needs_sample(&self, physical_calls: u64) -> bool {
        !matches!(self.readiness, PresetAudioReadiness::Failed(_))
            && physical_calls > self.latency_warmup.saturating_add(self.observed)
    }

    // Polls can run indefinitely between public drains. Allow a finite
    // warmup prefix plus one channel of due reports. The observed calls
    // form a suffix of every valid stream, so check its oldest excess slot.
    pub(super) fn check_backlog(&mut self, held: &[ProcessOutcomeReport]) {
        if held
            .iter()
            .rev()
            .nth(REPORT_CHANNEL_CAPACITY)
            .is_some_and(|call| call.provenance == ProcessOutcomeProvenance::Observed)
        {
            self.fail(PresetOutputFailure::Undrained);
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

    fn sample_output(&mut self) -> PresetAudioReadiness {
        if self.preset_outcomes.horizon.is_none() {
            return PresetAudioReadiness::Failed(PresetOutputFailure::Unavailable);
        }
        let status = self.dispatch.control().status().snapshot();
        if status.outcome_overflows != 0 {
            self.preset_outcomes.fail(PresetOutputFailure::Overflow);
        }
        if self.preset_outcomes.needs_sample(status.physical_calls) {
            let batch = self.take_outcomes();
            self.preset_outcomes.check_backlog(&batch.outcomes);
            self.held_outcomes = Some(batch);
        }
        if status.endpoint_errors != 0 {
            self.preset_outcomes.fail(PresetOutputFailure::Unavailable);
        }
        self.preset_outcomes.readiness
    }
}

impl SplitPreset {
    // Activation, control and the public drain share this attachment.
    // Preserve the first miss even after revocation drops the surface.
    pub(super) fn sample_output(
        &self,
        surface: Option<&mut GenerationSurface>,
    ) -> PresetAudioReadiness {
        if let failure @ PresetAudioReadiness::Failed(_) = self.output.get() {
            return failure;
        }
        let unavailable = PresetAudioReadiness::Failed(PresetOutputFailure::Unavailable);
        if self.failed() {
            return unavailable;
        }
        let readiness = surface
            .filter(|s| s.generation == self.generation)
            .and_then(|s| s.nodes.get_mut(&self.processor))
            .and_then(|node| {
                (node.dispatch.control().endpoint_detach_token() == Some(self.endpoint))
                    .then_some(node)
            })
            .map_or(unavailable, NodeSurface::sample_output);
        self.output.set(readiness);
        readiness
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
        {
            return Some(preset.sample_output(self.surface.as_mut()));
        }
        let surface = self
            .surface
            .as_mut()
            .filter(|s| s.generation == generation)?;
        let node = surface.nodes.get_mut(&processor)?;
        Some(node.sample_output())
    }

    /// Feed the engine before it polls the master. The ordinary report
    /// drain may have already harvested any prefix of this same sequence.
    #[doc(hidden)]
    pub fn sample_preset_output(&mut self, active_generation: u64) {
        if let Some(preset) = &self.split_preset
            && preset.generation == active_generation
        {
            preset.sample_output(self.surface.as_mut());
        }
    }
}

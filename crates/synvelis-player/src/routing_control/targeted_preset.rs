//! Isolated control surfaces installed only after reserved publication.
use super::{
    BTreeMap, ControlOwner, GenerationSurface, NodeSurface, ParamCatalog,
    ParameterEnumerationStatus, PluginBindingSession, PluginReportDrain, PluginStateEndpoint,
    ProcessOutcomeProvenance, ProcessOutcomeSubstitution, ProcessStatus, ProcessorControl,
    ProcessorId, Project, ProjectRevision, QuiescentPresetControlEvidence, ReadbackOwner,
    RoutingControlDispatch, RoutingSourceMap, TraceContext, port_capability_generation,
};
use crate::routing_engine::{
    PreparedRouting, RoutingEngine, RoutingPrecommitError,
    targeted_preset::{ReusePublishError, VendedAttachment, exact_pair, project_scope},
};
use ruviform_plugin_core::ParameterSnapshot;
use ruviform_plugin_host::{PluginHost, QuiescedStateCapture};
use std::{cell::RefCell, path::Path, rc::Rc};
use synvelis_project::{RoutingActivationReceipt, RoutingCompileRequest, RoutingFault};

impl RoutingControlDispatch {
    /// Exercise actual complete-batch refusal on the next prepared publication.
    #[cfg(feature = "binding-replay-test")]
    #[doc(hidden)]
    pub fn oversize_next_preset_for_test(&mut self) {
        self.oversize_next_preset = true;
    }

    /// Identity observed during exact pre-start restore. No read hook or
    /// command is sent to the playing endpoint. This is evidence about
    /// authored content only, never a snapshot of private processing state.
    #[must_use]
    #[doc(hidden)]
    pub fn restored_preset_provenance(
        &self,
        generation: u64,
        previous: PluginStateEndpoint,
        host: &Rc<RefCell<PluginHost>>,
        reference: &synvelis_project::preset_state::PluginPresetStateRef,
    ) -> Option<&ruviform_plugin_core::PluginProvenance> {
        let surface = self.surface.as_ref()?;
        let endpoint = surface
            .nodes
            .get(&previous.processor)?
            .parameter_snapshot
            .as_ref()?;
        if surface.generation != generation
            || !endpoint.is_report_source(&PluginReportDrain::new(Rc::clone(host)), previous.handle)
        {
            return None;
        }
        let restored = endpoint.restored_preset(generation)?;
        (restored.reference == *reference).then_some(&restored.provenance)
    }

    pub(crate) fn check_live_preset_source(
        &mut self,
        generation: u64,
        previous: PluginStateEndpoint,
        host: &Rc<RefCell<PluginHost>>,
    ) -> Result<(), RoutingFault> {
        let refuse = RoutingFault::SpeculativeMismatch;
        // An initial/reopened graph can already route during warmup. It
        // cannot serve as the verified source of a live preset yet.
        if !matches!(
            self.preset_audio_readiness(generation, previous.processor),
            Some(super::PresetAudioReadiness::Observed(_))
        ) {
            return Err(RoutingFault::PresetOutputUnavailable);
        }
        let old = self
            .static_preset_node(generation, previous.processor)
            .ok_or(refuse)?;
        let endpoint = old.parameter_snapshot.as_ref().ok_or(refuse)?;
        let restored = endpoint.restored_preset(generation).ok_or(refuse)?;
        let actual = host.try_borrow().map_err(|_| refuse)?;
        // Work may still be in flight. A reported loss is a veto, never
        // infer a completed or quiescent call from these counters.
        let audio = actual.audio_counters(previous.handle).ok_or(refuse)?;
        if !crate::routing_engine::targeted_preset::lossless_preset_audio(&audio) {
            return Err(RoutingFault::PluginUnavailable);
        }
        if self.preset_activation_pending()
            || old.boundary.is_some()
            || !endpoint.is_report_source(&PluginReportDrain::new(Rc::clone(host)), previous.handle)
            || !old
                .dispatch
                .unchanged_live_preset(old.initial_musical_plan, &restored.parameters)
            || actual.lifecycle_state(previous.handle)
                != Some(ruviform_plugin_core::LifecycleState::Processing)
            || actual.runner_sharing(previous.handle)
                != Ok(ruviform_plugin_host::RunnerSharing::Dedicated)
        {
            return Err(refuse);
        }
        Ok(())
    }

    fn prepare_preset_surface(
        map: &RoutingSourceMap,
        candidate: &Project,
        target: ProcessorId,
        control: ProcessorControl,
        catalogs: &ParamCatalog,
    ) -> Result<GenerationSurface, RoutingFault> {
        let context = TraceContext {
            project_id: map.project_id,
            project_revision: map.project_revision,
            graph_generation: map.generation,
        };
        let mut next = GenerationSurface::prepare(context, candidate, catalogs)
            .map_err(|_| RoutingFault::BadSourceMap)?;
        let node = Self::make_node(&mut next, candidate, target, control)
            .ok_or(RoutingFault::PluginUnavailable)?;
        next.nodes.insert(target, node);
        next.report.controlled_processors.push(target);
        let musical = Self::sync_surface_musical_transport(&mut next, candidate, true);
        if !musical.refresh_errors.is_empty()
            || !next.report.unbound.is_empty()
            || !next.report.without_control.is_empty()
        {
            return Err(RoutingFault::PluginCapabilityChanged);
        }
        Ok(next)
    }

    fn install_preset_surface(&mut self, next: GenerationSurface, old: NodeSurface) {
        self.retiring_target = Some((next.generation, old));
        self.last_observed_loop_discontinuity = false;
        self.last_block = None;
        self.surface = Some(next);
    }

    fn checked_preset_surface(
        &mut self,
        engine: &RoutingEngine,
        prepared: &mut PreparedRouting,
        candidate: &Project,
        previous: PluginStateEndpoint,
        host: &Rc<RefCell<PluginHost>>,
    ) -> Result<GenerationSurface, RoutingFault> {
        let refuse = || RoutingFault::SpeculativeMismatch;
        let target = previous.processor;
        let state = candidate
            .plugin_instances
            .instances
            .get(&target)
            .and_then(|owner| owner.authored_state.as_ref())
            .ok_or_else(refuse)?;
        let surface = self.surface.as_mut().ok_or_else(refuse)?;
        if surface.trace_context.project_id != candidate.project_id
            || !Self::surface_is_current(surface, candidate)
        {
            return Err(refuse());
        }
        let old = surface.nodes.get_mut(&target).ok_or_else(refuse)?;
        if !old.parameter_snapshot.as_ref().is_some_and(|endpoint| {
            endpoint.is_report_source(&PluginReportDrain::new(Rc::clone(host)), previous.handle)
        }) {
            return Err(refuse());
        }
        let old_control =
            VendedAttachment::from_control(target, old.dispatch.node(), old.dispatch.control())
                .ok_or_else(refuse)?;
        // Read the cached binding. A fresh L1 query could contend with
        // process calls on the split owner.
        let Some(ParameterEnumerationStatus::Current(parameters)) =
            old.dispatch.boundary_dispatch_mut().parameter_status()
        else {
            return Err(refuse());
        };
        let control = prepared.take_preset_control(engine, previous, &old_control)?;
        let mut next = Self::prepare_preset_surface(
            &prepared.source_map,
            candidate,
            target,
            control,
            &surface.catalogs,
        )?;
        let node = next.nodes.get_mut(&target).ok_or_else(refuse)?;
        let proof =
            VendedAttachment::from_control(target, node.dispatch.node(), node.dispatch.control())
                .ok_or_else(refuse)?;
        let actual = prepared.check_preset_control(engine, host, state, &proof)?;
        // Generation tokens belong to individual host instances. Compare
        // capabilities across instances, and the exact snapshot on the new one.
        if next.plan != surface.plan
            || actual.params() != parameters.params()
            || !matches!(node.dispatch.boundary_dispatch_mut().parameter_status(),
                Some(ParameterEnumerationStatus::Current(bound)) if *bound == actual)
        {
            return Err(RoutingFault::PluginCapabilityChanged);
        }
        Ok(next)
    }

    pub(crate) fn check_split_preset_surface(
        &mut self,
        engine: &RoutingEngine,
        prepared: &mut PreparedRouting,
        candidate: &Project,
        previous: PluginStateEndpoint,
        host: &Rc<RefCell<PluginHost>>,
    ) -> Result<(), RoutingFault> {
        self.checked_preset_surface(engine, prepared, candidate, previous, host)?;
        Ok(())
    }

    /// Stage a single stopped processor's new control bindings and verify
    /// the actual, still-unplayed Dedicated instance. Only the reserved
    /// graph publication may commit history. The old control stays alive
    /// until the first observed block of the published generation.
    ///
    /// # Errors
    /// Any ownership, state, parameter, control or reservation refusal
    /// leaves the old control surface in place.
    #[doc(hidden)]
    #[expect(
        clippy::too_many_arguments,
        reason = "The old observed owner and the prepared Project are independently pinned."
    )]
    pub fn publish_stopped_preset<E>(
        &mut self,
        engine: &mut RoutingEngine,
        prepared: PreparedRouting,
        candidate: &Project,
        revision: ProjectRevision,
        previous: PluginStateEndpoint,
        host: &Rc<RefCell<PluginHost>>,
        parameters: &ParameterSnapshot,
        precommit: impl FnOnce() -> Result<(), E>,
    ) -> Result<RoutingActivationReceipt, RoutingPrecommitError<E>> {
        let refuse = || RoutingPrecommitError::Routing(RoutingFault::SpeculativeMismatch);
        let target = previous.processor;
        let prior_generation = engine.rt_status().active_generation;
        if !engine.owns_stopped_rt()
            || !self.is_quiescent_for_preset(prior_generation, target)
            || self.preset_activation_pending()
            || candidate.routing.processors.len() != 1
        {
            return Err(refuse());
        }
        if !matches!(self.parameter_status(target),
            Some(ParameterEnumerationStatus::Current(bound)) if bound == parameters)
        {
            return Err(refuse());
        }
        self.publish_single_preset(
            engine, prepared, candidate, revision, previous, host, precommit,
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "The processor, host and Project pins cross one commit boundary"
    )]
    pub(crate) fn publish_single_preset<E>(
        &mut self,
        engine: &mut RoutingEngine,
        mut prepared: PreparedRouting,
        candidate: &Project,
        revision: ProjectRevision,
        previous: PluginStateEndpoint,
        host: &Rc<RefCell<PluginHost>>,
        precommit: impl FnOnce() -> Result<(), E>,
    ) -> Result<RoutingActivationReceipt, RoutingPrecommitError<E>> {
        let refuse = || RoutingPrecommitError::Routing(RoutingFault::SpeculativeMismatch);
        let target = previous.processor;
        let prior_generation = engine.rt_status().active_generation;
        let next = self
            .checked_preset_surface(engine, &mut prepared, candidate, previous, host)
            .map_err(RoutingPrecommitError::Routing)?;
        if !engine.owns_stopped_rt() {
            self.check_live_preset_source(prior_generation, previous, host)
                .map_err(RoutingPrecommitError::Routing)?;
        }
        let surface = self.surface.as_mut().ok_or_else(refuse)?;
        #[cfg(feature = "binding-replay-test")]
        if std::mem::take(&mut self.oversize_next_preset) {
            // Exceed the SDK's 64-command reservation before committing.
            let removal = prepared
                .compiled
                .plan
                .schedule
                .iter()
                .find_map(|step| Some((step.node, step.pslot?)))
                .unwrap();
            prepared.compiled.removes.resize(65, removal);
        }
        let receipt = engine.publish_with_precommit(
            prepared,
            candidate,
            revision,
            prior_generation,
            precommit,
        )?;
        let old = surface
            .nodes
            .remove(&target)
            .expect("the old surface is exclusively held");
        self.install_preset_surface(next, old);
        Ok(receipt)
    }

    /// Exact ordinary two-track scope; active modulation, authored plugin
    /// parameter bindings, TIM03 and all other graphs keep their existing
    /// typed refusal. A newly edited project follows the ordinary rebuild.
    #[doc(hidden)]
    #[must_use]
    pub fn supports_stopped_targeted_preset(project: &Project, processor: ProcessorId) -> bool {
        project_scope(project, processor)
            && !project
                .control
                .targets
                .values()
                .any(|t| matches!(t.owner, ControlOwner::Processor(_)) && t.capability.is_some())
    }

    /// Same-attachment settled controls for both actual nodes. No state
    /// capture of the non-target and no queued transport/plan replay.
    #[doc(hidden)]
    #[must_use]
    pub fn is_quiescent_for_targeted_preset(
        &self,
        generation: u64,
        processor: ProcessorId,
    ) -> bool {
        if !self.queue.is_empty() || self.preset_activation_pending() {
            return false;
        }
        let Some(surface) = self.surface.as_ref() else {
            return false;
        };
        surface.generation == generation
            && !surface.clock_epoch_diverged
            && !Self::targeted_window_unverified(surface)
            && surface.nodes.len() == 2
            && surface.nodes.contains_key(&processor)
            && surface.report.without_control.is_empty()
            && surface.report.unbound.is_empty()
            && surface.report.musical_refresh_errors.is_empty()
            && surface.nodes.values().all(|node| {
                node.boundary.is_none()
                    && node.session.bindings().next().is_none()
                    && node.staged_transport.is_empty()
                    && node.scheduled_transport.is_empty()
                    && node.transport.is_quiescent_preset_origin()
                    && node.dispatch.is_quiescent_for_preset()
                    && node.held_outcomes.is_none()
                    && !node.preset_outcomes.physical_discontinuous
                    && node.observed_end == Some(node.preset_outcomes.physical_end)
            })
    }

    /// Actual selected attachment proof used by the pre-existing
    /// HostQuiesced capture path. Both controls must first be current.
    #[doc(hidden)]
    #[must_use]
    pub fn quiescent_targeted_preset_control_evidence(
        &mut self,
        generation: u64,
        active_generation: Option<u64>,
        target: ProcessorId,
    ) -> Option<QuiescentPresetControlEvidence> {
        if active_generation != Some(generation)
            || !self.is_quiescent_for_targeted_preset(generation, target)
        {
            return None;
        }
        let surface = self.surface.as_mut()?;
        for node in surface.nodes.values_mut() {
            if !node
                .preset_outcomes
                .fully_observed(&node.dispatch.control().status().snapshot())
            {
                return None;
            }
        }
        let node = surface.nodes.get_mut(&target)?;
        let control = node.dispatch.control();
        Some(QuiescentPresetControlEvidence {
            endpoint: control.endpoint_detach_token()?,
            physical_calls: control.status().snapshot().physical_calls,
            observed_calls: node.preset_outcomes.observed,
            latency_warmup_calls: node.preset_outcomes.latency_warmup,
            window_confirmed: node.observed_end == Some(node.preset_outcomes.physical_end),
        })
    }

    fn targeted_attachments(
        &mut self,
        generation: u64,
        target: ProcessorId,
    ) -> Option<BTreeMap<ProcessorId, VendedAttachment>> {
        if !self.is_quiescent_for_targeted_preset(generation, target) {
            return None;
        }
        let surface = self.surface.as_mut()?;
        surface
            .nodes
            .iter_mut()
            .map(|(processor, node)| {
                if !node
                    .session
                    .is_current(surface.capability_generation, generation)
                    || node.session.processor() != *processor
                    || node.session.node() != node.dispatch.node()
                {
                    return None;
                }
                let ledger = node.preset_outcomes;
                let graph_node = node.dispatch.node();
                let control = node.dispatch.control();
                if !ledger.fully_observed(&control.status().snapshot()) {
                    return None;
                }
                Some((
                    *processor,
                    VendedAttachment::from_control(*processor, graph_node, control)?,
                ))
            })
            .collect()
    }

    /// Prepare the isolated new target and its full control surface before
    /// reserving the graph/history transaction. On success only, rebind the
    /// unchanged physical non-target to the new generation using the same
    /// dispatcher, transport mirror and physical observation ledger.
    #[doc(hidden)]
    #[expect(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        reason = "Single finite preparation, owner recheck, commit, and retained-control adoption boundary."
    )]
    pub fn publish_stopped_targeted_preset<E>(
        &mut self,
        engine: &mut RoutingEngine,
        request: &RoutingCompileRequest,
        current: &Project,
        revision: ProjectRevision,
        candidate: &Project,
        target: ProcessorId,
        media_root: &Path,
        host: &Rc<RefCell<PluginHost>>,
        captured: &QuiescedStateCapture,
        precommit: impl FnOnce() -> Result<(), E>,
    ) -> Result<RoutingActivationReceipt, RoutingPrecommitError<E>> {
        let refuse = || RoutingPrecommitError::Routing(RoutingFault::SpeculativeMismatch);
        if !Self::supports_stopped_targeted_preset(current, target)
            || !exact_pair(current, candidate, target)
        {
            return Err(refuse());
        }
        let old_generation = engine.rt_status().active_generation;
        let prior_controls = self
            .targeted_attachments(old_generation, target)
            .ok_or_else(refuse)?;
        let surface = self.surface.as_ref().ok_or_else(refuse)?;
        if surface.trace_context.project_id != current.project_id
            || surface.trace_context.project_revision != revision
            || surface.capability_generation != port_capability_generation(current)
            || surface.plan.is_stale(current)
        {
            return Err(refuse());
        }
        let retained_id = surface
            .nodes
            .keys()
            .copied()
            .find(|p| *p != target)
            .ok_or_else(refuse)?;
        let retained = surface.nodes.get(&retained_id).ok_or_else(refuse)?;
        let retained_end = retained.preset_outcomes.physical_end;
        if retained_end == 0 {
            return Err(refuse());
        }
        let mut prepared = engine
            .prepare_targeted_preset_with(
                request,
                current,
                revision,
                candidate,
                target,
                media_root,
                host,
                Some(&prior_controls),
                Some(captured),
            )
            .map_err(|reason| RoutingPrecommitError::Routing(reason.fault()))?;
        let control = prepared.take_target_control(engine).ok_or_else(refuse)?;
        let mut next = Self::prepare_preset_surface(
            prepared.source_map(),
            candidate,
            target,
            control,
            &surface.catalogs,
        )
        .map_err(RoutingPrecommitError::Routing)?;
        let generation = next.generation;
        let trace_context = next.trace_context;
        let mut new_node = next.nodes.remove(&target).ok_or_else(refuse)?;
        let graph_node = new_node.dispatch.node();
        let new_proof =
            VendedAttachment::from_control(target, graph_node, new_node.dispatch.control())
                .ok_or_else(refuse)?;
        // Existing physical old dispatch is still authoritative. Re-read it
        // after preparing target and before the graph reservation.
        let controls = self
            .targeted_attachments(old_generation, target)
            .ok_or_else(refuse)?;
        let receipt = engine
            .publish_targeted_preset_with(
                prepared,
                current,
                revision,
                candidate,
                host,
                Some(&controls),
                Some(&new_proof),
                Some(captured),
                precommit,
            )
            .map_err(|error| match error {
                ReusePublishError::Proof(reason) => RoutingPrecommitError::Routing(reason.fault()),
                ReusePublishError::Activation(error) => RoutingPrecommitError::Activation(error),
                ReusePublishError::Precommit(error) => RoutingPrecommitError::Precommit(error),
            })?;
        // Every retained identity and node admission was proved above;
        // no fallible operation can be reported as rolled back here.
        let mut old_surface = self
            .surface
            .take()
            .expect("checked old surface stays borrowed by this transaction");
        let old_target = old_surface
            .nodes
            .remove(&target)
            .expect("checked target owner");
        let mut retained = old_surface
            .nodes
            .remove(&retained_id)
            .expect("checked non-target owner");
        let plugin = retained.session.plugin().clone();
        let instance = retained.session.instance_id();
        let graph_node = retained.dispatch.node();
        retained.session = PluginBindingSession::attach(
            retained.dispatch.control(),
            graph_node,
            retained_id,
            plugin,
            generation,
            next.capability_generation,
            instance,
        );
        retained.dispatch.update_context(trace_context);
        // Readback authority is generation-specific; Do not relabel an old
        // accepted report after the same physical attachment is retained.
        retained.readback = ReadbackOwner::new(
            trace_context.project_revision,
            retained.dispatch.boundary_dispatch_mut().parameter_status(),
            false,
        );
        retained.targeted_offset = Some(retained_end);
        retained.targeted_first = true;
        new_node.targeted_offset = Some(0);
        new_node.targeted_first = true;
        next.nodes.insert(retained_id, retained);
        next.nodes.insert(target, new_node);
        next.report.controlled_processors = next.nodes.keys().copied().collect();
        self.install_preset_surface(next, old_target);
        Ok(receipt)
    }

    /// True while a retained local physical window is not yet verified.
    /// This is not a device-clock synchronization or a predicted receipt.
    #[doc(hidden)]
    #[must_use]
    pub fn targeted_control_unverified(&self) -> bool {
        self.surface
            .as_ref()
            .is_some_and(Self::targeted_window_unverified)
    }

    pub(super) fn targeted_window_unverified(surface: &GenerationSurface) -> bool {
        surface.targeted_window_invalid || surface.nodes.values().any(|node| node.targeted_first)
    }

    pub(super) fn verify_targeted_first_window(
        surface: &mut GenerationSurface,
        start: u64,
        frames: u32,
    ) -> bool {
        if surface.targeted_window_invalid {
            return false;
        }
        let mut valid = true;
        for node in surface.nodes.values_mut() {
            let Some(offset) = node.targeted_offset else {
                continue;
            };
            let Some(expected) = start.checked_add(offset) else {
                valid = false;
                continue;
            };
            if expected.checked_add(u64::from(frames)).is_none() || frames == 0 {
                valid = false;
                continue;
            }
            if !node.targeted_first {
                continue;
            }
            let batch = node.take_outcomes();
            let exact = start == 0
                && batch.outcome_overflows_before == 0
                && batch.outcome_overflows_after == 0
                && matches!(batch.outcomes.as_slice(),[report] if report.start==expected && report.frames==frames
                    && report.result.status != ProcessStatus::Error
                    && matches!(report.provenance,ProcessOutcomeProvenance::Observed | ProcessOutcomeProvenance::Substituted(ProcessOutcomeSubstitution::LatencyWarmup)));
            valid &= exact;
            node.targeted_first = false;
            // The public ordinary outcome drain must receive this exact
            // upstream record, never a reconstituted/synthetic report.
            node.held_outcomes = Some(batch);
        }
        surface.targeted_window_invalid = !valid;
        valid
    }
}

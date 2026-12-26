//! Finite stopped multiowner preset adoption. The old control surface is
//! kept out of the candidate until graph + history have committed together.
use super::{
    Arc, BTreeMap, ControlGraph, ControlOwner, GenerationSurface, NodeSurface,
    ParameterEnumerationStatus, PluginBindingSession, ProcessOutcomeProvenance,
    ProcessOutcomeSubstitution, ProcessStatus, ProcessorId, Project, ProjectRevision,
    QuiescentPresetControlEvidence, ReadbackOwner, RoutingControlDispatch, SurfaceReport,
    TraceContext, port_capability_generation,
};
use crate::routing_engine::{
    RoutingEngine, RoutingPrecommitError,
    targeted_preset::{ReusePublishError, VendedAttachment, exact_pair, project_scope},
};
use ruviform_plugin_host::{PluginHost, QuiescedStateCapture};
use std::{cell::RefCell, path::Path, rc::Rc};
use synvelis_project::{RoutingActivationReceipt, RoutingCompileRequest, RoutingFault};

#[derive(Clone, Copy)]
pub(super) struct RetainedManualBinding {
    pub(super) processor: ProcessorId,
    pub(super) target: synvelis_project::ParameterTargetId,
    pub(super) invalid: bool,
}

impl RoutingControlDispatch {
    /// Exact ordinary two-track scope. The only retained bound extension
    /// is one static continuous parameter on the unchanged non-target.
    /// Selected target bindings, active modulation, TIM03 and other
    /// shapes keep their existing typed refusal.
    #[doc(hidden)]
    #[must_use]
    pub fn supports_stopped_targeted_preset(project: &Project, processor: ProcessorId) -> bool {
        if !project_scope(project, processor) {
            return false;
        }
        let mut bindings =
            project.control.targets.values().filter(|t| {
                matches!(t.owner, ControlOwner::Processor(_)) && t.capability.is_some()
            });
        let Some(binding) = bindings.next() else {
            return true;
        };
        bindings.next().is_none()
            && matches!(binding.owner, ControlOwner::Processor(owner) if owner != processor)
            && binding.role == synvelis_project::ParameterRole::ProcessorParam
            && binding.time_scope == synvelis_project::AutomationTimeScope::ProjectMusical
            && binding.kind == synvelis_project::ValueKind::Continuous
            && binding.mapping == synvelis_project::ParamMapping::Linear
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
        if !self.queue.is_empty() || self.retiring_target.is_some() {
            return false;
        }
        let Some(surface) = self.surface.as_ref() else {
            return false;
        };
        surface.generation == generation
            && !surface.clock_epoch_diverged
            && !Self::targeted_window_unverified(surface)
            && surface
                .retained_manual_binding
                .is_none_or(|pin| !pin.invalid)
            && surface.nodes.len() == 2
            && surface.nodes.contains_key(&processor)
            && surface.report.without_control.is_empty()
            && surface.report.unbound.is_empty()
            && surface.report.musical_refresh_errors.is_empty()
            && surface.report.bound_targets <= 1
            && surface.nodes.iter().all(|(owner, node)| {
                let count = node.session.bindings().count();
                node.boundary.is_none()
                    && count <= 1
                    && (*owner != processor || count == 0)
                    && node.report_targets.len() == count
                    && node.write_rejections.is_empty()
                    && node
                        .session
                        .bindings()
                        .all(|binding| node.report_targets.contains(&binding.synvelis_target))
                    && node.staged_transport.is_empty()
                    && node.scheduled_transport.is_empty()
                    && node.transport.is_quiescent_preset_origin()
                    && node.dispatch.is_quiescent_for_preset()
                    && node.targeted_first_outcome.is_none()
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

    // Qualify an unchanged retained control against the actual same physical
    // dispatcher. The existing valid token is checked before bind; bind
    // with that exact token only constructs the new local session record.
    // No queue/plan, old session or live parameter is modified.
    fn prepare_retained_session(
        node: &mut NodeSurface,
        candidate: &Project,
        generation: u64,
        capability: u64,
    ) -> Option<PluginBindingSession> {
        let old = node.session.bindings().next().cloned();
        let processor = node.session.processor();
        let plugin = node.session.plugin().clone();
        let instance = node.session.instance_id();
        let mut expected =
            candidate.control.targets.values().filter(|t| {
                t.owner == ControlOwner::Processor(processor) && t.capability.is_some()
            });
        if expected.next().map(|t| t.id) != old.as_ref().map(|binding| binding.synvelis_target)
            || expected.next().is_some()
        {
            return None;
        }
        let graph_node = node.dispatch.node();
        let mut session = PluginBindingSession::attach(
            node.dispatch.control(),
            graph_node,
            processor,
            plugin,
            generation,
            capability,
            instance,
        );
        let Some(old) = old else {
            return Some(session);
        };
        let observed = node.parameter_snapshot.as_ref()?.query().ok()?;
        let dispatch = node.dispatch.boundary_dispatch_mut();
        if !matches!(&observed, ParameterEnumerationStatus::Current(_))
            || dispatch.parameter_status() != Some(&observed)
            || dispatch.resolve_write(old.synvelis_target).ok()?.param != old.plugin_param
        {
            return None;
        }
        let fresh = session
            .bind(dispatch, candidate, old.synvelis_target, &[])
            .ok()?;
        if fresh.plugin != old.plugin
            || fresh.instance_id != old.instance_id
            || fresh.node != old.node
            || fresh.plugin_param != old.plugin_param
            || fresh.capability_generation != old.capability_generation
            || fresh.graph_generation == old.graph_generation
        {
            return None;
        }
        Some(session)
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
        let map = prepared.source_map();
        let generation = map.generation;
        let trace_context = TraceContext {
            project_id: map.project_id,
            project_revision: map.project_revision,
            graph_generation: generation,
        };
        let plan = ControlGraph::compile(candidate)
            .map_err(|_| RoutingPrecommitError::Routing(RoutingFault::BadSourceMap))?;
        let mut next = GenerationSurface {
            generation,
            current_owner: Arc::new(()),
            capability_generation: port_capability_generation(candidate),
            clock_epoch_diverged: false,
            targeted_window_invalid: false,
            retained_manual_binding: None,
            trace_context,
            nodes: BTreeMap::new(),
            catalogs: surface.catalogs.clone(),
            scratch: plan.scratch(),
            plan,
            report: SurfaceReport {
                generation,
                ..SurfaceReport::default()
            },
        };
        let control = prepared.take_target_control(engine).ok_or_else(refuse)?;
        let node = Self::make_node(&mut next, candidate, target, control).ok_or_else(refuse)?;
        next.nodes.insert(target, node);
        next.report.controlled_processors.push(target);
        let musical = Self::sync_surface_musical_transport(&mut next, candidate, true);
        if !musical.refresh_errors.is_empty()
            || !next.report.unbound.is_empty()
            || !next.report.without_control.is_empty()
        {
            return Err(refuse());
        }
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
        // Prepare the extra bound record locally against the actual unchanged
        // non-target snapshot. Querying the selected old handle after
        // capture remains forbidden.
        let retained_session = Self::prepare_retained_session(
            self.surface
                .as_mut()
                .and_then(|s| s.nodes.get_mut(&retained_id))
                .ok_or_else(refuse)?,
            candidate,
            generation,
            next.capability_generation,
        )
        .ok_or_else(refuse)?;
        next.retained_manual_binding =
            retained_session
                .bindings()
                .next()
                .map(|binding| RetainedManualBinding {
                    processor: retained_id,
                    target: binding.synvelis_target,
                    invalid: false,
                });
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
        retained.session = retained_session;
        next.report.bound_targets += retained.session.bindings().count();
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
        self.retiring_target = Some((generation, old_target));
        self.last_observed_loop_discontinuity = false;
        self.last_block = None;
        self.surface = Some(next);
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

    /// Whether this surface contains a retained static processor binding
    /// whose only qualified delivery is an explicit manual-origin write.
    #[doc(hidden)]
    #[must_use]
    pub fn targeted_bound_manual_only(&self) -> bool {
        self.surface
            .as_ref()
            .is_some_and(Self::targeted_bound_surface)
    }

    pub(super) fn targeted_bound_surface(surface: &GenerationSurface) -> bool {
        surface.retained_manual_binding.is_some()
    }

    pub(super) fn current_targeted_manual_node(
        node: &mut NodeSurface,
        target: synvelis_project::ParameterTargetId,
        position: ruviform_media_core::MediaTime,
    ) -> bool {
        if node.targeted_offset.is_none()
            || position != ruviform_media_core::MediaTime::new(0, node.session.frame_base())
            || !node.transport.is_quiescent_preset_origin()
            || !node.staged_transport.is_empty()
            || !node.scheduled_transport.is_empty()
            || !node.dispatch.is_quiescent_for_preset()
            || node.observed_end != Some(node.preset_outcomes.physical_end)
            || !node
                .preset_outcomes
                .fully_observed(&node.dispatch.control().status().snapshot())
        {
            return false;
        }
        let Some(binding) = node.session.binding(target) else {
            return false;
        };
        let Some(endpoint) = &node.parameter_snapshot else {
            return false;
        };
        let Ok(observed) = endpoint.query() else {
            return false;
        };
        let dispatch = node.dispatch.boundary_dispatch_mut();
        matches!(&observed, ParameterEnumerationStatus::Current(_))
            && dispatch.parameter_status() == Some(&observed)
            && dispatch
                .resolve_write(target)
                .is_ok_and(|resolved| resolved.param == binding.plugin_param)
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
            let batch = node.dispatch.control().drain_process_outcomes_with_loss();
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
            node.targeted_first_outcome = Some(batch);
        }
        surface.targeted_window_invalid = !valid;
        valid
    }
}

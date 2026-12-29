//! Non-RT join of the actual physical call, the scheduler ledger and the
//! graph input clock. A projected `TransportMirror` span by itself cannot
//! associate a device timestamp with a plugin.

use super::{
    Arc, BTreeMap, CurrentControlError, CurrentControlPin, CurrentControlRequest, DispatchCycle,
    ParameterEnumerationStatus, ProcessorId, Project, ProjectRevision, RoutingControlDispatch,
    ScheduledPlanInstallEvidence, TickReport,
};
use crate::routing_engine::ObservedCallback;

#[derive(Default)]
pub(super) struct ControllerNode {
    pub(super) owner: Arc<()>,
    pub(super) notices_current: bool,
    pub(super) observed: Option<ObservedCallback>,
}

impl ControllerNode {
    pub(super) fn retire(&mut self) {
        // A rescan can reissue every numeric label, including the ParamId.
        if Arc::strong_count(&self.owner) > 1 {
            self.owner = Arc::new(());
        }
        self.notices_current = false;
        self.observed = None;
    }
}

impl RoutingControlDispatch {
    /// Fill the real SDK command queue without staging a plan or changing
    /// transport. This isolates a refused atomic group from the Busy gate.
    #[cfg(feature = "binding-replay-test")]
    #[must_use]
    pub fn fill_controller_queue_for_test(
        &mut self,
        processor: ProcessorId,
        limit: usize,
    ) -> Option<usize> {
        let node = self.surface.as_mut()?.nodes.get_mut(&processor)?;
        let control = node.dispatch.control();
        let mut count = 0;
        while count < limit && control.set_clock_anchor(None).is_ok() {
            count += 1;
        }
        Some(count)
    }

    /// Observe one completed split callback on the ordinary dispatch ledger.
    /// Enable bounded physical-call diagnostics for subsequent calls. Only
    /// an unsplit, lossless node call at the graph input can supply a pin.
    #[must_use]
    pub fn observe_controller_block(
        &mut self,
        callback: &ObservedCallback,
    ) -> Option<BTreeMap<ProcessorId, DispatchCycle>> {
        let block = callback.block;
        let cycles =
            self.observe_block_frames(block.generation, block.call_start_frame, block.call_frames)?;
        for node in self.surface.as_mut()?.nodes.values_mut() {
            if node.boundary.is_none() || Some(node.session.node()) != callback.latent_node {
                continue;
            }
            let control = node.dispatch.control();
            control.set_transport_diagnostics_enabled(true);
            let batch = control.drain_transport_diagnostics_with_loss();
            let ([call], Some(span)) = (batch.records.as_slice(), node.last_span.as_ref()) else {
                continue;
            };
            let Some(tempo) = node
                .dispatch
                .last_plan()
                .and_then(|plan| plan.tempo_map.as_ref())
            else {
                continue;
            };
            if batch.transport_diagnostics_overflows_after == 0
                && call.span_relative_start == 0
                && call.start == block.call_start_frame
                && call.frames == block.call_frames
                && call.start == span.start.frame()
                && span.deliverable
                && call.start.checked_add(u64::from(call.frames)) == Some(span.end.frame())
                && call.transport_generation == span.ctx.transport_generation.get()
                && call.plan_generation == span.ctx.plan_generation.get()
                && call.media_position == callback.graph.start
                && call.media_position.base() == span.ctx.position_base
                && call.media_position.value() == span.ctx.position_ticks
                && call.tempo_revision == callback.tempo_revision
                && tempo
                    .media_to_beat(call.media_position)
                    .is_ok_and(|beat| call.exact_position == Some(beat))
                && node.dispatch.last_plan_musical_is_current()
            {
                node.controller.observed = Some(callback.clone());
            }
        }
        Some(cycles)
    }

    /// Pin the sole latency source of a verified input callback. A real
    /// report-source notice drain and the same currently published host
    /// parameter snapshot are required in addition to scheduler receipts.
    #[must_use]
    pub fn capture_controller_node(
        &mut self,
        project: &Project,
        revision: ProjectRevision,
        callback: &ObservedCallback,
    ) -> Option<CurrentControlPin> {
        let id = callback.latent_node?;
        let surface = self.surface.as_mut()?;
        // Replacing a whole control tick is safe only when this node owns
        // every plugin target. Other topologies keep their ordinary tick.
        if surface.nodes.len() != 1 || surface.targeted_window_invalid {
            return None;
        }
        let (&processor, node) = surface
            .nodes
            .iter_mut()
            .find(|(_, n)| n.session.node() == id)?;
        let verified = node.controller.observed.as_ref()?;
        let endpoint = node.parameter_snapshot.as_ref()?;
        if !node.controller.notices_current
            || !verified.is_latest()
            || !callback.is_latest()
            || !verified.same_graph(callback)
            || verified.block != callback.block
            || verified.graph != callback.graph
            || verified.device_end != callback.device_end
            || endpoint.fresh_report_bound(surface.generation).is_none()
        {
            return None;
        }
        let status = endpoint.query().ok()?;
        if !matches!(status, ParameterEnumerationStatus::Current(_))
            || node.dispatch.boundary_dispatch_mut().parameter_status() != Some(&status)
        {
            return None;
        }
        self.capture_current_control(
            project,
            revision,
            processor,
            Some(callback.block.generation),
        )
        .ok()
    }

    /// Stage a single scheduled control tick for the proven input node.
    /// With no manual references this still evaluates authored automation,
    /// without introducing an implicit Play or replacing the plan twice.
    /// On refusal no part of the tick is retained for a future generation.
    ///
    /// # Errors
    /// Stale host or callback authority, busy node or atomic stage refusal.
    pub fn tick_at_controller_head(
        &mut self,
        project: &Project,
        revision: ProjectRevision,
        callback: &ObservedCallback,
        request: CurrentControlRequest<'_>,
    ) -> Result<(TickReport, ScheduledPlanInstallEvidence), CurrentControlError> {
        let current = self
            .capture_controller_node(project, revision, callback)
            .ok_or(CurrentControlError::RetiredPin)?;
        if !current.same_owner(request.pin) {
            return Err(CurrentControlError::RetiredPin);
        }
        let node = self
            .surface
            .as_ref()
            .and_then(|surface| surface.nodes.get(&current.processor))
            .ok_or(CurrentControlError::ChangedBinding)?;
        let beat = node
            .dispatch
            .last_plan()
            .and_then(|plan| plan.tempo_map.as_ref())
            .and_then(|tempo| tempo.media_to_beat(callback.graph.end).ok())
            .map(synvelis_project::BeatPoint::from_beat);
        if request.scheduled.position != callback.graph.end || beat != Some(request.scheduled.pos) {
            return Err(CurrentControlError::WrongWindow);
        }
        let count = node.report_targets.len();
        let staged = self.stage_current_batch(project, request)?;
        let tick = TickReport {
            attached: true,
            generation: callback.block.generation,
            nodes_dispatched: 1,
            evaluated: count,
            events: count,
            ..TickReport::default()
        };
        Ok((tick, staged.installs[0].clone()))
    }
}

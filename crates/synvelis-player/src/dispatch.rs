//! PC-B parameter dispatch: host-resolved [`TimedParamEvent`]s routed
//! into a live plugin node through the ruviform plugin bridge (issue
//! #43). This module is the **non-RT orchestration surface**: it owns
//! the `TargetId` binding table, the plan builder and install path,
//! and the dispatch ledger that projects plan events to observable
//! stages. The RT delivery itself lives in `PluginNode` (upstream,
//! already alloc-free); a caller wires `attach` + `GraphRuntime` and
//! hands this module the resulting [`PluginNodeControl`].
//!
//! Rejection contract: every failure to write is a typed
//! [`DispatchError`] — upstream [`ParamWriteRejection`] tokens are
//! preserved verbatim so the surface matches
//! `synvelis_project::Error::WriteRejected`; unbound/defunct bindings
//! get explicit tokens (`param_unresolved` / `param_defunct`) and a
//! binding↔event `param_id` mismatch is refused as `param_mismatch`.
//! No rejection is ever converted to a success.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::sync::Arc;

use ruviform_audio_plugin_bridge::{
    DispatchStage, FrameBaseMismatch, InstallPlanError, InstallValidatedPlanError, NodeReport,
    NodeStatus, ParamBinding, ParamDispatchLedger, ParamPlanValidationError, ParamTargetTable,
    ParamValueObservation, ParamWriteToken, ParamWriteValidationError, ParameterObservationError,
    PluginNodeControl, ScheduledControlRejectionKind, TargetId, TargetResolution,
};
use ruviform_graph::NodeId;
use ruviform_media_core::{
    EngineFrame, MediaTime, MidiEvent, PlanGeneration, ScheduleCorrelationToken, TimeBase,
    TransportCommand, TransportGeneration, TransportPlan, TransportPlanBuilder, TransportSpan,
};
use ruviform_plugin_core::{
    CapabilityGeneration, EventKind, ParamId, ParamInfo, ParamWriteMeans, ParamWriteRejection,
    ParameterEnumerationStatus, ParameterIdLineage, TimedParamEvent, check_param_write_capability,
};
use synvelis_project::ParameterTargetId;

use crate::musical_transport::PlanMusicalTransport;

/// Typed failures of the dispatch surface.
#[derive(Debug)]
#[non_exhaustive]
pub enum DispatchError {
    /// The write was rejected. `rejection` keeps the upstream
    /// [`ruviform_plugin_core::ParamWriteRejection`] token
    /// (`param_readonly`, `param_not_automatable`, `param_unknown`, …)
    /// or a binding-level token (`param_unresolved`, `param_defunct`,
    /// `param_mismatch`).
    WriteRejected {
        /// The attempted means/stage (`"bind"`, `"resolve"`,
        /// `"dispatch"`).
        means: String,
        /// The rejection token.
        rejection: String,
    },
    /// A staged control/plan message was dropped because the bounded
    /// node queue was full — retry is the caller's policy.
    QueueFull,
    /// An event position could not be represented in the plan's frame
    /// base.
    PositionUnrepresentable,
    /// An empty write batch was submitted — there is no plan to
    /// stage, and staging one would still mark the previous plan's
    /// `Scheduled` entries `PlanReplaced` and clear the node's live
    /// plan. Nothing is staged or requested.
    Empty,
    /// `frame_base` differs from the node's attach-time frame base —
    /// rejected before any plan is built or staged, so the node's
    /// live plan and queue are untouched (Ruviform #307 verified
    /// context). `expected`/`actual` keep the upstream
    /// [`FrameBaseMismatch`] values.
    FrameBaseMismatch(FrameBaseMismatch),
}

impl fmt::Display for DispatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WriteRejected { means, rejection } => {
                write!(f, "write via {means} rejected: {rejection}")
            }
            Self::QueueFull => write!(f, "plugin-node control queue full"),
            Self::PositionUnrepresentable => {
                write!(f, "event position not representable in plan frame base")
            }
            Self::Empty => write!(f, "empty write batch — nothing staged"),
            Self::FrameBaseMismatch(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for DispatchError {}

fn rejected(means: &str, reason: impl fmt::Display) -> DispatchError {
    DispatchError::WriteRejected {
        means: means.into(),
        rejection: reason.to_string(),
    }
}

fn plan_rejected(error: ParamPlanValidationError) -> DispatchError {
    if let ParamPlanValidationError::Event {
        error: ParamWriteValidationError::Write(reason),
        ..
    } = error
    {
        rejected("dispatch", reason)
    } else {
        rejected("dispatch", error)
    }
}

fn install_rejected(error: InstallPlanError) -> DispatchError {
    match error {
        InstallPlanError::QueueFull(_) => DispatchError::QueueFull,
        InstallPlanError::FrameBaseMismatch(mismatch) => DispatchError::FrameBaseMismatch(mismatch),
        other => rejected("dispatch", other),
    }
}

/// Maps a synvelis [`ParameterTargetId`] to a bridge [`TargetId`].
/// Stable ids come from a monotonic generator whose values fit in
/// `u64`; the conversion is injective within one table. Callers must
/// gate on [`in_range`] first — truncating an out-of-range raw id
/// would alias onto another bound target.
fn to_target_id(target: ParameterTargetId) -> TargetId {
    #[allow(clippy::cast_possible_truncation)]
    TargetId(target.raw() as u64)
}

/// Whether `target` fits the bridge's `u64` id space — the gate for
/// every `to_target_id` call (a truncated raw id aliases onto a
/// real bound target).
pub(crate) fn in_range(target: ParameterTargetId) -> bool {
    target.raw() <= u128::from(u64::MAX)
}

/// One atomic scheduled-control group resolution drained from a node.
///
/// `Accepted` is group validation/commit evidence only, not per-item
/// application. Terminal item outcomes are the rejection variants plus
/// ordinary scheduler receipts whose correlation echo identifies the
/// applied item.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ScheduledControlObservation {
    /// The upstream node validated and committed the whole group.
    Accepted {
        /// Node-local group sequence.
        group: u64,
    },
    /// The upstream node atomically rejected the whole group. Every
    /// item receives one terminal report in enqueue order.
    Rejected {
        /// Node-local group sequence.
        group: u64,
        /// Zero-based item index within the group.
        item: usize,
        /// Typed root cause or `GroupAborted` for sibling items.
        kind: ScheduledControlRejectionKind,
        /// Consumer-minted correlation token echoed verbatim.
        correlation: ScheduleCorrelationToken,
        /// Absolute epoch-scoped apply coordinate echoed verbatim.
        apply_at: EngineFrame,
    },
}

/// The drained result of one [`ParamDispatch::observe_cycle`]:
/// latest per-target ledger observations plus every scheduler
/// receipt drained this cycle. Receipts are `Copy` projections —
/// the `CommandId` correlation token stays inside the scheduler.
#[derive(Debug)]
pub struct DispatchCycle {
    /// Latest observation per synvelis target after report
    /// application and call-window projection.
    pub observations: Vec<(ParameterTargetId, ParamValueObservation)>,
    /// Every [`ruviform_media_core::AppliedReceipt`] drained this
    /// cycle, in drain order.
    pub receipts: Vec<ruviform_media_core::AppliedReceipt>,
    /// Every atomic scheduled-control group resolution drained this
    /// cycle, in report drain order.
    pub scheduled_control: Vec<ScheduledControlObservation>,
}

/// Semantic kind of one scheduled plan install. The kind explains
/// provenance; it never changes the upstream atomicity contract.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum ScheduledPlanKind {
    /// Rebuild of the current musical transport source.
    MusicalRefresh,
    /// Automation/parameter event replacement batch.
    AutomationParams,
    /// Staged clip MIDI replacement/reinstall.
    MidiClip,
}

/// A validated plan minted for scheduled installation. The plan is
/// composition truth, not delivery evidence: nothing here has been
/// enqueued, committed, or applied yet.
#[derive(Clone, Debug)]
pub struct MintedPlan {
    /// The newly minted plan.
    pub plan: Arc<TransportPlan<EventKind>>,
    /// Capability generation returned by upstream plan validation when
    /// the plan contains capability-gated parameter events.
    pub capability_generation: Option<CapabilityGeneration>,
    /// Write tokens used for capability validation.
    pub tokens: Vec<ParamWriteToken>,
    /// Replacement staged-MIDI content when this install changes it.
    pub staged_midi: Option<Vec<(i64, MidiEvent)>>,
    /// New parameter writes introduced by this batch. Preserved events
    /// are intentionally absent; trace rewrite re-attributes them.
    pub writes: Vec<(ParameterTargetId, TimedParamEvent)>,
    /// Complete musical source this composition carries into later mints.
    pub musical_transport: Option<PlanMusicalTransport>,
}

/// Consumer-owned lifecycle of one scheduled plan install. This is
/// install evidence, not event delivery evidence.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PlanInstallLifecycle {
    /// Validation and minting succeeded in memory.
    Prepared,
    /// The atomic control group reached the node control queue.
    Queued,
    /// Upstream validated and committed the group to its scheduler.
    Scheduled,
    /// A correlation-echo scheduler receipt confirmed application.
    Applied,
    /// A correlation-echo typed rejection terminated the install.
    Rejected,
    /// The bounded correlation window expired before attribution.
    Expired,
}

/// Public snapshot of one scheduled install record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanInstallRecord {
    /// Consumer-minted correlation token.
    pub correlation: ScheduleCorrelationToken,
    /// Install semantic kind.
    pub kind: ScheduledPlanKind,
    /// Minted plan generation.
    pub plan_generation: PlanGeneration,
    /// Composition generation this install replaced, when one existed.
    pub previous_plan_generation: Option<PlanGeneration>,
    /// Capability stamp when present.
    pub capability_generation: Option<CapabilityGeneration>,
    /// Current install lifecycle state.
    pub lifecycle: PlanInstallLifecycle,
    /// Requested absolute apply frame.
    pub requested_frame: EngineFrame,
    /// Applied frame echoed by the scheduler receipt, when applied.
    pub applied_frame: Option<EngineFrame>,
}

#[derive(Clone)]
struct CompositionSnapshot {
    plan: Option<Arc<TransportPlan<EventKind>>>,
    tokens: Vec<ParamWriteToken>,
    staged_midi: Vec<(i64, MidiEvent)>,
    musical_transport: Option<PlanMusicalTransport>,
}

struct ScheduledInstallEntry {
    record: PlanInstallRecord,
    minted: MintedPlan,
    previous: CompositionSnapshot,
}

/// Bounded consumer-owned ledger for scheduled installs. Upstream's
/// parameter ledger remains event-projection material only; it does
/// not own this lifecycle.
struct PlanInstallLedger {
    entries: VecDeque<ScheduledInstallEntry>,
    // Preparing a group must not age out evidence of an earlier queued
    // install. Keep the uncommitted tail separately until atomic enqueue.
    prepared: VecDeque<ScheduledInstallEntry>,
    queued_groups: VecDeque<Vec<ScheduleCorrelationToken>>,
    capacity: usize,
    expired: u64,
}

impl PlanInstallLedger {
    fn new() -> Self {
        Self {
            entries: VecDeque::new(),
            prepared: VecDeque::new(),
            queued_groups: VecDeque::new(),
            capacity: 64,
            expired: 0,
        }
    }

    fn prepare(
        &mut self,
        correlation: ScheduleCorrelationToken,
        kind: ScheduledPlanKind,
        minted: MintedPlan,
        previous: CompositionSnapshot,
        requested_frame: EngineFrame,
    ) {
        // A legal upstream group holds at most 64 items. An oversized
        // group may still be rejected after minting; it must never evict
        // a committed record, nor make preparation storage unbounded.
        if self.prepared.len() == self.capacity {
            self.prepared.pop_front();
        }
        self.prepared.push_back(ScheduledInstallEntry {
            record: PlanInstallRecord {
                correlation,
                kind,
                plan_generation: minted.plan.generation,
                previous_plan_generation: previous.plan.as_ref().map(|plan| plan.generation),
                capability_generation: minted.capability_generation,
                lifecycle: PlanInstallLifecycle::Prepared,
                requested_frame,
                applied_frame: None,
            },
            minted,
            previous,
        });
    }

    fn commit(&mut self, correlation: ScheduleCorrelationToken) {
        let Some(index) = self
            .prepared
            .iter()
            .position(|e| e.record.correlation == correlation)
        else {
            return;
        };
        let mut entry = self
            .prepared
            .remove(index)
            .expect("prepared entry at index");
        if self.entries.len() == self.capacity
            && let Some(evicted) = self.entries.pop_front()
            && !matches!(
                evicted.record.lifecycle,
                PlanInstallLifecycle::Applied | PlanInstallLifecycle::Rejected
            )
        {
            self.expired = self.expired.saturating_add(1);
        }
        entry.record.lifecycle = PlanInstallLifecycle::Queued;
        self.entries.push_back(entry);
    }

    fn records(&self) -> Vec<PlanInstallRecord> {
        // Keep the existing last-64 public view even during preparation.
        let skip = (self.entries.len() + self.prepared.len()).saturating_sub(self.capacity);
        self.entries
            .iter()
            .chain(&self.prepared)
            .skip(skip)
            .map(|entry| entry.record.clone())
            .collect()
    }
}

/// The non-RT dispatch orchestrator for one attached plugin node.
///
/// Owns the `TargetId → (node, param)` binding table and the dispatch
/// ledger; turns a batch of lowered [`TimedParamEvent`]s into a
/// generation-tagged [`TransportPlan`] staged on the node.
pub struct ParamDispatch {
    /// The graph node this dispatch drives.
    node: NodeId,
    /// Application-target → binding table.
    table: ParamTargetTable,
    /// Scheduled→Dispatched/Dropped observation ledger.
    ledger: ParamDispatchLedger,
    /// The node's non-RT control handle.
    control: PluginNodeControl,
    /// Plan frame base (engine frames; one tick == one frame).
    frame_base: TimeBase,
    /// Next plan generation to mint.
    next_generation: u64,
    /// The last staged plan — `observe` projects through exactly this,
    /// so a stale/foreign `Arc` can never misattribute stages.
    last_plan: Option<Arc<TransportPlan<EventKind>>>,
    last_plan_tokens: Vec<ParamWriteToken>,
    revoked_capability: Option<CapabilityGeneration>,
    /// The plan generation the node's scheduler last reported live in
    /// an [`ruviform_media_core::AppliedReceipt`] — the node's own
    /// truth. `None` until any receipt arrives. Projection is gated
    /// on it matching `last_plan`'s generation: a `install_plan`
    /// apply rejected inside the scheduler (budget, stale epoch)
    /// leaves the receipt's generation on the previous plan, proving
    /// our staged plan never ran.
    scheduler_gen: Option<PlanGeneration>,
    /// `(node, param)` → owning synvelis target — keeps ledger
    /// attribution honest by refusing a second target on one param.
    param_owners: BTreeMap<(NodeId, ParamId), ParameterTargetId>,
    /// The node's staged clip MIDI content — `(engine frame,
    /// MidiEvent)` pairs merged into every plan this dispatcher
    /// mints (TIM-02 node delivery, synvelis#623). The node's live
    /// plan is single (`install_plan` replaces wholesale), so clip
    /// content and param batches can only coexist inside one
    /// merged plan; keeping the set here makes "a plan carries the
    /// node's full event picture" a dispatcher-level invariant —
    /// every mint path (`dispatch`, `dispatch_midi`,
    /// `clear_midi_plan`) produces it, never the callers.
    staged_midi: Vec<(i64, MidiEvent)>,
    /// Complete project-owned musical source applied to every plan this
    /// dispatcher mints. `None` is the honest unavailable state — never
    /// a partial tempo-map/PPQN pair or a fixed fallback.
    musical_transport: Option<PlanMusicalTransport>,
    /// Consumer-owned scheduled plan-install lifecycle ledger.
    install_ledger: PlanInstallLedger,
    /// Newest scheduled composition used only as mint input. Physical
    /// observation keeps projecting through `last_plan` until the
    /// correlated scheduler receipt proves application.
    scheduled_composition: Option<CompositionSnapshot>,
}

impl ParamDispatch {
    /// A dispatcher for `node` behind `control`, building plans in
    /// `frame_base` (the engine frame base — e.g.
    /// `TimeBase::sample_rate(48_000)`).
    ///
    /// `frame_base` **must equal** the node's attach-time
    /// `AttachConfig::frame_base` — verified through
    /// [`PluginNodeControl::check_frame_base`] (Ruviform #307) before
    /// anything is staged. A mismatch is a typed
    /// [`DispatchError::FrameBaseMismatch`] carrying the upstream
    /// expected/actual values; without the check a foreign base would
    /// silently scale event positions, `Seek` re-anchors, and
    /// observation windows.
    ///
    /// # Errors
    /// [`DispatchError::FrameBaseMismatch`] when `frame_base` differs
    /// from the attach-time base.
    pub fn new(
        control: PluginNodeControl,
        node: NodeId,
        frame_base: TimeBase,
    ) -> Result<Self, DispatchError> {
        control
            .check_frame_base(frame_base)
            .map_err(DispatchError::FrameBaseMismatch)?;
        Ok(Self {
            node,
            table: ParamTargetTable::new(),
            ledger: ParamDispatchLedger::new(),
            control,
            frame_base,
            next_generation: 1,
            last_plan: None,
            last_plan_tokens: Vec::new(),
            revoked_capability: None,
            scheduler_gen: None,
            param_owners: BTreeMap::new(),
            staged_midi: Vec::new(),
            musical_transport: None,
            install_ledger: PlanInstallLedger::new(),
            scheduled_composition: None,
        })
    }

    /// The graph node this dispatcher drives.
    #[must_use]
    pub const fn node(&self) -> NodeId {
        self.node
    }

    /// Attachment authority minted with the actual node control.
    pub(crate) const fn node_status(&self) -> &Arc<NodeStatus> {
        self.control.status()
    }

    /// The underlying node control handle for transport requests.
    /// Note [`ParamDispatch::observe`] drains the report channel
    /// unconditionally — consumers attached through
    /// `HeadlessDriver` must not expect to drain receipts/faults
    /// themselves once blocks run.
    ///
    /// Out-of-band pushes through this handle (`seek`,
    /// `device_restart`, a direct `install_plan`, …) bypass the
    /// dispatcher: the ledger's last-plan tracking and the driver's
    /// fabricated span/cursor assumptions are not updated, and
    /// `SetClock` re-anchors the cursor `dispatch`/`observe` compute
    /// against. Consumers that need those operations should go
    /// through `HeadlessDriver::seek`/activation, which keeps the
    /// dispatcher consistent.
    pub fn control(&mut self) -> &mut PluginNodeControl {
        &mut self.control
    }

    /// The plan frame base this dispatcher builds positions in.
    #[must_use]
    pub const fn frame_base(&self) -> TimeBase {
        self.frame_base
    }

    /// The generation of the last staged plan, if any — what the
    /// node's scheduler would stamp on span contexts once the
    /// `install_plan` applies.
    #[must_use]
    pub fn last_plan_generation(&self) -> Option<PlanGeneration> {
        self.last_plan.as_ref().map(|plan| plan.generation)
    }

    /// The plan generation the node scheduler last reported live in a
    /// drained receipt. `None` means there is no scheduler evidence yet;
    /// it is never treated as proof that a staged install succeeded.
    pub(crate) const fn scheduler_plan_generation(&self) -> Option<PlanGeneration> {
        self.scheduler_gen
    }

    /// The node's staged clip MIDI content — merged into every plan
    /// this dispatcher mints. Empty on attach and after
    /// [`Self::clear_midi_plan`].
    #[must_use]
    pub fn staged_midi(&self) -> &[(i64, MidiEvent)] {
        &self.staged_midi
    }

    /// Staging immediately on top of a prepared/queued/scheduled replacement
    /// can be undone when that pending plan is applied. The immediate,
    /// single-clip admission path must leave that owner alone.
    pub(crate) const fn has_pending_composition(&self) -> bool {
        self.scheduled_composition.is_some()
    }

    /// The last plan this dispatcher staged, if any. Test and evidence
    /// callers use this to inspect the exact generation, event payload,
    /// tempo revision, tempo map, and PPQN the node was given.
    #[must_use]
    pub fn last_plan(&self) -> Option<&Arc<TransportPlan<EventKind>>> {
        self.last_plan.as_ref()
    }

    /// Replaces the complete musical source future plans carry. Returns
    /// `true` when the persisted project basis changed. This method does
    /// not install a plan by itself; initial attachment must not mint an
    /// empty discontinuity, while existing plans are refreshed through
    /// [`Self::refresh_musical_plan`].
    pub fn set_musical_transport(&mut self, source: Option<PlanMusicalTransport>) -> bool {
        let changed = match (&self.musical_transport, &source) {
            (None, None) => false,
            (Some(current), Some(next)) => !current.same_project_basis(next),
            _ => true,
        };
        if changed {
            self.musical_transport = source;
        }
        changed
    }

    /// Whether the last staged plan already carries the currently desired
    /// musical source. No plan is vacuously current — absence of content
    /// must not trigger an empty install.
    #[must_use]
    pub fn last_plan_musical_is_current(&self) -> bool {
        let Some(plan) = &self.last_plan else {
            return true;
        };
        match &self.musical_transport {
            Some(source) => source.plan_carries(plan),
            None => plan.tempo_map.is_none() && plan.musical_ppqn.is_none(),
        }
    }

    /// Rebuilds the last staged plan with the current musical source,
    /// preserving every event position, source sequence, payload, and
    /// optional transport-generation binding. No `Play` is requested: a
    /// musical refresh must not re-anchor transport. Returns `None` when
    /// no plan has been staged yet.
    ///
    /// # Errors
    /// [`DispatchError::PositionUnrepresentable`] when a previously
    /// representable event cannot be rebuilt, or [`DispatchError::QueueFull`]
    /// when the node control queue refuses the install.
    pub fn refresh_musical_plan(
        &mut self,
    ) -> Result<Option<Arc<TransportPlan<EventKind>>>, DispatchError> {
        let Some(previous) = self.last_plan.clone() else {
            return Ok(None);
        };
        let mut builder = self.next_plan_builder();
        for event in &previous.events {
            let result = if let Some(generation) = event.transport_generation {
                builder.bound_event(
                    event.position,
                    event.source_sequence,
                    generation,
                    event.payload,
                )
            } else {
                builder.event(event.position, event.source_sequence, event.payload)
            };
            result.map_err(|_| DispatchError::PositionUnrepresentable)?;
        }
        let plan = Arc::new(builder.build());
        self.install_plan(Arc::clone(&plan), None)?;
        self.record_plan(&plan);
        self.last_plan = Some(Arc::clone(&plan));
        Ok(Some(plan))
    }

    fn record_plan(&mut self, plan: &TransportPlan<EventKind>) {
        self.ledger.mark_plan_replaced();
        let tokens = &self.last_plan_tokens;
        if self.revoked_capability.is_none() || tokens.is_empty() {
            self.ledger.record_plan(plan, &self.table, self.node);
            return;
        }
        if self.validate_minted_capability(plan, tokens).is_err() {
            return;
        }
        if tokens
            .iter()
            .all(|token| self.table.target_for(self.node, token.param()) == Some(token.target()))
        {
            self.ledger.record_plan(plan, &self.table, self.node);
            return;
        }
        // `ruviform#2099`: the pinned SDK's reverse lookup can select a
        // historical token retained for typed rejection. Give the ledger
        // only this plan's validated owners. This temporary table is never
        // used for write admission or installed on the node.
        let Some(status @ ParameterEnumerationStatus::Current(_)) = self.parameter_status() else {
            return;
        };
        let mut owners = ParamTargetTable::new();
        if owners
            .sync_parameter_status(self.node, status.clone(), &self.control)
            .is_err()
        {
            return;
        }
        for token in tokens {
            if owners
                .bind_with_capability(token.target(), self.node, token.param())
                .is_err()
            {
                return;
            }
        }
        self.ledger.record_plan(plan, &owners, self.node);
    }

    fn next_plan_builder(&mut self) -> TransportPlanBuilder<EventKind> {
        let source = self.musical_transport.clone();
        self.next_plan_builder_with_source(source)
    }

    fn next_plan_builder_with_source(
        &mut self,
        source: Option<PlanMusicalTransport>,
    ) -> TransportPlanBuilder<EventKind> {
        let generation = PlanGeneration::new(self.next_generation);
        self.next_generation = self.next_generation.wrapping_add(1);
        let builder = self.control.plan_builder(generation);
        match source {
            Some(source) => source.apply(builder),
            None => builder,
        }
    }

    /// Binds `target` to the plugin-local `param`, validated against
    /// the plugin's live `params` enumeration. A `param` already
    /// owned by a different target is refused — the ledger attributes
    /// plan events by `(node, param)`, so a shared binding would
    /// silently misattribute the second target's writes.
    ///
    /// # Errors
    /// [`DispatchError::WriteRejected`] with the upstream
    /// `param_unknown` token when `params` does not enumerate `param`,
    /// `param_target_out_of_range` when `target` exceeds the `u64`
    /// bridge id space, or `param_in_use` when `param` is bound to a
    /// different target.
    pub fn bind(
        &mut self,
        target: ParameterTargetId,
        param: ParamId,
        params: &[ParamInfo],
    ) -> Result<ParamBinding, DispatchError> {
        if self.parameter_status().is_some() {
            return Err(rejected(
                "bind",
                ParamWriteRejection::CapabilityGenerationMismatch,
            ));
        }
        self.check_param_owner(target, param)?;
        let binding = self
            .table
            .bind(to_target_id(target), self.node, param, params)
            .map_err(|reason| rejected("bind", reason))?;
        self.record_param_owner(target, param);
        Ok(binding)
    }

    fn check_param_owner(
        &self,
        target: ParameterTargetId,
        param: ParamId,
    ) -> Result<(), DispatchError> {
        if !in_range(target) {
            return Err(DispatchError::WriteRejected {
                means: "bind".into(),
                rejection: "param_target_out_of_range".into(),
            });
        }
        if let Some(owner) = self.param_owners.get(&(self.node, param))
            && *owner != target
        {
            return Err(DispatchError::WriteRejected {
                means: "bind".into(),
                rejection: "param_in_use".into(),
            });
        }
        Ok(())
    }

    fn record_param_owner(&mut self, target: ParameterTargetId, param: ParamId) {
        self.param_owners
            .retain(|key, owner| !(key.0 == self.node && *owner == target));
        self.param_owners.insert((self.node, param), target);
    }

    /// The last host-owned parameter publication observed for this node.
    #[must_use]
    pub fn parameter_status(&self) -> Option<&ParameterEnumerationStatus> {
        self.table.parameter_status(self.node)
    }

    /// Synchronizes an instance's host publication on the control plane.
    ///
    /// # Errors
    /// Returns a lineage limit error; capability validation then fails closed.
    pub fn sync_parameter_status(
        &mut self,
        status: ParameterEnumerationStatus,
    ) -> Result<(), ParameterObservationError> {
        if let Some(ParameterEnumerationStatus::Current(previous)) = self.parameter_status()
            && !matches!(&status, ParameterEnumerationStatus::Current(next)
                if previous.generation() == next.generation())
        {
            let generation = previous.generation();
            self.control.invalidate_parameter_capability(generation);
            self.revoked_capability = self.revoked_capability.max(Some(generation));
            // Keep historical tokens for typed rejection, not as live ID owners.
            self.param_owners.clear();
        }
        if let ParameterEnumerationStatus::Invalidated {
            last_generation, ..
        } = status
        {
            self.revoked_capability = self.revoked_capability.max(Some(last_generation));
        }
        self.table
            .sync_parameter_status(self.node, status, &self.control)
    }

    pub(crate) fn snapshot_bind_candidate(
        &mut self,
        target: ParameterTargetId,
        param: ParamId,
    ) -> Result<(ruviform_plugin_core::ParamFlags, f64, f64, f64), DispatchError> {
        if in_range(target)
            && let Some(token) = self.table.resolve_token(to_target_id(target))
        {
            if token.param() != param {
                return Err(rejected("bind", "param_mismatch"));
            }
            self.table
                .validate_token_write(token, ParamWriteMeans::TimedEvent)
                .map_err(|error| rejected("bind", error))?;
        }
        self.check_param_owner(target, param)?;
        let Some(status @ ParameterEnumerationStatus::Current(snapshot)) = self.parameter_status()
        else {
            return Err(rejected(
                "bind",
                ParamWriteRejection::CapabilityGenerationMismatch,
            ));
        };
        if let Some(row) = snapshot.params().iter().find(|row| row.id == param) {
            self.check_capability_not_revoked(snapshot.generation())?;
            check_param_write_capability(
                status,
                ParameterIdLineage::Current,
                param,
                snapshot.generation(),
                ParamWriteMeans::TimedEvent,
            )
            .map_err(|error| rejected("bind", error))?;
            return Ok((row.flags, row.min_value, row.max_value, row.default_value));
        }
        // Only the bridge knows whether an absent id is a tombstone.
        match self
            .table
            .bind_with_capability(to_target_id(target), self.node, param)
        {
            Err(reason) => Err(rejected("bind", reason)),
            Ok(_) => unreachable!("the bridge cannot bind an id absent from its snapshot"),
        }
    }

    fn check_capability_not_revoked(
        &self,
        generation: CapabilityGeneration,
    ) -> Result<(), DispatchError> {
        if self
            .revoked_capability
            .is_some_and(|revoked| generation <= revoked)
        {
            return Err(rejected(
                "dispatch",
                ParamWriteRejection::CapabilityGenerationMismatch,
            ));
        }
        Ok(())
    }

    pub(crate) fn commit_snapshot_binding(
        &mut self,
        target: ParameterTargetId,
        param: ParamId,
    ) -> Result<ParamWriteToken, DispatchError> {
        let id = to_target_id(target);
        if let Some(token) = self.table.resolve_token(id) {
            return Ok(token);
        }
        let token = self
            .table
            .bind_with_capability(id, self.node, param)
            .map_err(|error| rejected("bind", error))?;
        self.record_param_owner(target, param);
        Ok(token)
    }

    /// Revalidates `target`'s binding against the plugin's live
    /// `params` enumeration — a param dropped by the plugin flips the
    /// binding defunct so later `resolve_write` returns
    /// `param_defunct`. Returns `false` when the binding went defunct
    /// (or was absent), or when `target` exceeds the bridge id space.
    pub fn revalidate(&mut self, target: ParameterTargetId, params: &[ParamInfo]) -> bool {
        if self.parameter_status().is_some() || !in_range(target) {
            return false;
        }
        let ok = self
            .table
            .revalidate(to_target_id(target), self.node, params);
        if !ok {
            self.param_owners.retain(|_, owner| *owner != target);
        }
        ok
    }

    /// Drops `target`'s binding and its ownership record.
    pub fn unbind(&mut self, target: ParameterTargetId) -> bool {
        if !in_range(target) {
            return false;
        }
        self.param_owners.retain(|_, owner| *owner != target);
        self.table.unbind(to_target_id(target))
    }

    /// Marks every binding on this dispatcher's node defunct — e.g.
    /// after the plugin re-enumerated its parameters.
    pub fn invalidate_node(&mut self) {
        self.table.invalidate_node(self.node);
        self.param_owners.clear();
    }

    /// Resolves `target` to a live binding, refusing writes the table
    /// cannot honor.
    ///
    /// # Errors
    /// [`DispatchError::WriteRejected`] — `param_unresolved` when no
    /// binding exists, `param_defunct` when the binding failed
    /// revalidation against the plugin's enumeration.
    pub fn resolve_write(&self, target: ParameterTargetId) -> Result<ParamBinding, DispatchError> {
        if !in_range(target) {
            return Err(DispatchError::WriteRejected {
                means: "resolve".into(),
                rejection: "param_target_out_of_range".into(),
            });
        }
        match self.table.resolve(to_target_id(target)) {
            TargetResolution::Resolved(binding) => {
                if self.parameter_status().is_some() {
                    let token =
                        self.table
                            .resolve_token(to_target_id(target))
                            .ok_or_else(|| {
                                rejected(
                                    "resolve",
                                    ParamWriteRejection::CapabilityGenerationMismatch,
                                )
                            })?;
                    self.table
                        .validate_token_write(token, ParamWriteMeans::TimedEvent)
                        .map_err(|error| rejected("resolve", error))?;
                    self.check_capability_not_revoked(token.capability_generation())?;
                }
                Ok(binding)
            }
            TargetResolution::Unresolved => Err(DispatchError::WriteRejected {
                means: "resolve".into(),
                rejection: "param_unresolved".into(),
            }),
            TargetResolution::Defunct => Err(DispatchError::WriteRejected {
                means: "resolve".into(),
                rejection: "param_defunct".into(),
            }),
            other => Err(DispatchError::WriteRejected {
                means: "resolve".into(),
                rejection: format!("param_resolution_{other:?}"),
            }),
        }
    }

    fn validate_minted_capability(
        &self,
        plan: &TransportPlan<EventKind>,
        tokens: &[ParamWriteToken],
    ) -> Result<Option<CapabilityGeneration>, DispatchError> {
        let stamped = self.table.parameter_status(self.node).is_some()
            && plan
                .events
                .iter()
                .any(|event| matches!(event.payload, EventKind::ParamValue(_)));
        if !stamped {
            return Ok(None);
        }
        for token in tokens {
            self.check_capability_not_revoked(token.capability_generation())?;
        }
        self.table
            .validate_plan(self.node, plan, tokens)
            .map(Some)
            .map_err(plan_rejected)
    }

    /// Mints and validates one parameter replacement plan without
    /// enqueueing or committing it. This is the scheduled-install
    /// linearization point: oracle/enqueue failure leaves the live
    /// composition, ledger, and trace untouched.
    ///
    /// # Errors
    /// Same validation and position errors as
    /// [`Self::dispatch_with_transport_generations`].
    pub fn mint_param_plan_with_transport_generations(
        &mut self,
        writes: &[(
            ParameterTargetId,
            TimedParamEvent,
            Option<TransportGeneration>,
        )],
    ) -> Result<MintedPlan, DispatchError> {
        if writes.is_empty() {
            return Err(DispatchError::Empty);
        }
        let mut tokens = Vec::new();
        for (target, event, _) in writes {
            let binding = self.resolve_write(*target)?;
            if binding.param != event.event.param_id {
                return Err(DispatchError::WriteRejected {
                    means: "dispatch".into(),
                    rejection: "param_mismatch".into(),
                });
            }
            if let Some(token) = self.table.resolve_token(to_target_id(*target))
                && !tokens.contains(&token)
            {
                tokens.push(token);
            }
        }
        let composition = self.composition_snapshot();
        let mut builder = self.next_plan_builder_with_source(composition.musical_transport.clone());
        let mut seq = 0_u64;
        for (_, event, transport_generation) in writes {
            let result = if let Some(generation) = transport_generation {
                builder.bound_event(
                    event.position,
                    seq,
                    *generation,
                    EventKind::ParamValue(event.event),
                )
            } else {
                builder.event(event.position, seq, EventKind::ParamValue(event.event))
            };
            result.map_err(|_| DispatchError::PositionUnrepresentable)?;
            seq += 1;
        }
        for (frame, midi) in &composition.staged_midi {
            builder
                .event(
                    MediaTime::new(*frame, self.frame_base),
                    seq,
                    EventKind::Midi(*midi),
                )
                .map_err(|_| DispatchError::PositionUnrepresentable)?;
            seq += 1;
        }
        let plan = Arc::new(builder.build());
        let capability_generation = self.validate_minted_capability(&plan, &tokens)?;
        Ok(MintedPlan {
            plan,
            capability_generation,
            tokens,
            staged_midi: None,
            writes: writes
                .iter()
                .map(|(target, event, _)| (*target, *event))
                .collect(),
            musical_transport: composition.musical_transport,
        })
    }

    /// Mints a replacement plan carrying `events` as staged clip MIDI
    /// while preserving every non-MIDI event of the latest composed
    /// plan. Nothing is enqueued or committed here.
    ///
    /// # Errors
    /// Same as [`Self::dispatch_midi`].
    pub fn mint_midi_plan(
        &mut self,
        events: &[(i64, MidiEvent)],
    ) -> Result<MintedPlan, DispatchError> {
        if events.is_empty() {
            return Err(DispatchError::Empty);
        }
        let composition = self.composition_snapshot();
        let preserved: Vec<_> = composition
            .plan
            .iter()
            .flat_map(|plan| plan.events.iter().copied())
            .filter(|event| !matches!(event.payload, EventKind::Midi(_)))
            .collect();
        let mut builder = self.next_plan_builder_with_source(composition.musical_transport.clone());
        for event in &preserved {
            let result = if let Some(generation) = event.transport_generation {
                builder.bound_event(
                    event.position,
                    event.source_sequence,
                    generation,
                    event.payload,
                )
            } else {
                builder.event(event.position, event.source_sequence, event.payload)
            };
            result.map_err(|_| DispatchError::PositionUnrepresentable)?;
        }
        let mut seq = preserved
            .iter()
            .map(|event| event.source_sequence)
            .max()
            .map_or(0, |seq| seq.saturating_add(1));
        for (frame, midi) in events {
            builder
                .event(
                    MediaTime::new(*frame, self.frame_base),
                    seq,
                    EventKind::Midi(*midi),
                )
                .map_err(|_| DispatchError::PositionUnrepresentable)?;
            seq = seq.saturating_add(1);
        }
        let plan = Arc::new(builder.build());
        let tokens = composition.tokens.clone();
        let capability_generation = self.validate_minted_capability(&plan, &tokens)?;
        Ok(MintedPlan {
            plan,
            capability_generation,
            tokens,
            staged_midi: Some(events.to_vec()),
            writes: Vec::new(),
            musical_transport: composition.musical_transport,
        })
    }

    /// Mints the current musical-source refresh without installing it.
    /// All event positions, sequences, payloads, and transport-generation
    /// bindings are preserved from the latest composed plan; with no
    /// prior plan this mints the initial empty musical plan.
    ///
    /// # Errors
    /// [`DispatchError::PositionUnrepresentable`] if a preserved event
    /// cannot be represented in the verified frame base.
    pub fn mint_musical_refresh_plan(&mut self) -> Result<MintedPlan, DispatchError> {
        let composition = self.composition_snapshot();
        self.mint_musical_refresh_plan_from_composition(composition)
    }

    /// Mints a musical refresh for an explicitly supplied project-owned
    /// source without installing it or mutating the live musical source.
    /// This is the scheduled-install entry point: the source becomes
    /// composition truth only when the minted install is prepared, and
    /// live truth only when its correlated apply receipt arrives.
    ///
    /// # Errors
    /// Same as [`Self::mint_musical_refresh_plan`].
    pub fn mint_musical_refresh_plan_with_source(
        &mut self,
        source: PlanMusicalTransport,
    ) -> Result<MintedPlan, DispatchError> {
        let mut composition = self.composition_snapshot();
        composition.musical_transport = Some(source);
        self.mint_musical_refresh_plan_from_composition(composition)
    }

    fn mint_musical_refresh_plan_from_composition(
        &mut self,
        composition: CompositionSnapshot,
    ) -> Result<MintedPlan, DispatchError> {
        let preserved: Vec<_> = composition
            .plan
            .iter()
            .flat_map(|plan| plan.events.iter().copied())
            .collect();
        let mut builder = self.next_plan_builder_with_source(composition.musical_transport.clone());
        for event in &preserved {
            let result = if let Some(generation) = event.transport_generation {
                builder.bound_event(
                    event.position,
                    event.source_sequence,
                    generation,
                    event.payload,
                )
            } else {
                builder.event(event.position, event.source_sequence, event.payload)
            };
            result.map_err(|_| DispatchError::PositionUnrepresentable)?;
        }
        let plan = Arc::new(builder.build());
        let tokens = composition.tokens.clone();
        let capability_generation = self.validate_minted_capability(&plan, &tokens)?;
        Ok(MintedPlan {
            plan,
            capability_generation,
            tokens,
            staged_midi: None,
            writes: Vec::new(),
            musical_transport: composition.musical_transport,
        })
    }

    /// Commits a minted plan as the newest composed plan after its
    /// install has reached the lifecycle stage the caller considers
    /// authoritative. This mutates composition truth only; it is not
    /// application evidence by itself.
    pub fn commit_minted_plan(&mut self, minted: MintedPlan) -> Arc<TransportPlan<EventKind>> {
        self.apply_minted_ledger(&minted);
        minted.plan
    }

    /// Advances composition truth to a scheduled plan after the atomic
    /// group was accepted upstream. Event delivery evidence does not
    /// move here: ledger replacement/recording waits for the correlated
    /// apply receipt.
    pub fn commit_minted_composition(&mut self, minted: &MintedPlan) {
        if let Some(staged) = &minted.staged_midi {
            self.staged_midi.clone_from(staged);
        }
        self.last_plan_tokens.clone_from(&minted.tokens);
        self.last_plan = Some(Arc::clone(&minted.plan));
        self.musical_transport.clone_from(&minted.musical_transport);
    }

    /// Records the replacement/event projection material for a minted
    /// plan whose correlated scheduler receipt reports application.
    pub fn apply_minted_ledger(&mut self, minted: &MintedPlan) {
        self.commit_minted_composition(minted);
        self.record_plan(&minted.plan);
    }

    fn live_composition_snapshot(&self) -> CompositionSnapshot {
        CompositionSnapshot {
            plan: self.last_plan.clone(),
            tokens: self.last_plan_tokens.clone(),
            staged_midi: self.staged_midi.clone(),
            musical_transport: self.musical_transport.clone(),
        }
    }

    fn composition_snapshot(&self) -> CompositionSnapshot {
        self.scheduled_composition
            .clone()
            .unwrap_or_else(|| self.live_composition_snapshot())
    }

    fn composition_after(
        minted: &MintedPlan,
        previous: &CompositionSnapshot,
    ) -> CompositionSnapshot {
        CompositionSnapshot {
            plan: Some(Arc::clone(&minted.plan)),
            tokens: minted.tokens.clone(),
            staged_midi: minted
                .staged_midi
                .clone()
                .unwrap_or_else(|| previous.staged_midi.clone()),
            musical_transport: minted.musical_transport.clone(),
        }
    }

    fn refresh_scheduled_composition(&mut self) {
        self.scheduled_composition = self
            .install_ledger
            .prepared
            .iter()
            .rev()
            .chain(self.install_ledger.entries.iter().rev())
            .find(|entry| {
                matches!(
                    entry.record.lifecycle,
                    PlanInstallLifecycle::Prepared
                        | PlanInstallLifecycle::Queued
                        | PlanInstallLifecycle::Scheduled
                )
            })
            .map(|entry| Self::composition_after(&entry.minted, &entry.previous));
    }

    /// Prepares one minted install inside the caller-ordered batch. The
    /// scheduled mint-input composition advances so a later mint in the
    /// same batch can replace it, while the live composition, upstream
    /// queue, ledger, and physical observation remain unchanged. The
    /// lifecycle stays `Prepared` until atomic group enqueue succeeds. Non-RT.
    pub fn prepare_scheduled_install(
        &mut self,
        correlation: ScheduleCorrelationToken,
        kind: ScheduledPlanKind,
        minted: MintedPlan,
        requested_frame: EngineFrame,
    ) {
        let previous = self.composition_snapshot();
        self.scheduled_composition = Some(Self::composition_after(&minted, &previous));
        self.install_ledger
            .prepare(correlation, kind, minted, previous, requested_frame);
    }

    /// Marks one successfully enqueued atomic group. Correlations are
    /// the install items in caller order; transport-only entries simply
    /// do not appear in the install ledger. Non-RT.
    pub fn mark_scheduled_group_queued(&mut self, correlations: Vec<ScheduleCorrelationToken>) {
        for &correlation in &correlations {
            self.install_ledger.commit(correlation);
        }
        self.install_ledger.queued_groups.push_back(correlations);
    }

    /// Rolls back prepared installs in reverse caller order after batch
    /// validation, oracle approval, or atomic enqueue failed. Only
    /// `Prepared` entries are removed; queued/scheduled installs are
    /// upstream-visible lifecycle evidence and are never rewritten here.
    /// Non-RT.
    pub fn rollback_prepared_installs(&mut self, correlations: &[ScheduleCorrelationToken]) {
        self.install_ledger
            .prepared
            .retain(|entry| !correlations.contains(&entry.record.correlation));
        self.refresh_scheduled_composition();
    }

    /// Consumer-owned install lifecycle records currently inside the
    /// bounded correlation window. Non-RT diagnostic evidence.
    #[must_use]
    pub fn scheduled_install_records(&self) -> Vec<PlanInstallRecord> {
        self.install_ledger.records()
    }

    fn note_scheduled_group_accepted(&mut self) {
        let Some(correlations) = self.install_ledger.queued_groups.pop_front() else {
            return;
        };
        for correlation in correlations {
            if let Some(entry) = self
                .install_ledger
                .entries
                .iter_mut()
                .find(|entry| entry.record.correlation == correlation)
                && entry.record.lifecycle == PlanInstallLifecycle::Queued
            {
                entry.record.lifecycle = PlanInstallLifecycle::Scheduled;
            }
        }
    }

    fn note_scheduled_group_rejected(&mut self, fallback: ScheduleCorrelationToken) {
        let correlations = self
            .install_ledger
            .queued_groups
            .pop_front()
            .unwrap_or_else(|| vec![fallback]);
        for correlation in correlations {
            if let Some(entry) = self
                .install_ledger
                .entries
                .iter_mut()
                .find(|entry| entry.record.correlation == correlation)
                && !matches!(entry.record.lifecycle, PlanInstallLifecycle::Applied)
            {
                entry.record.lifecycle = PlanInstallLifecycle::Rejected;
            }
        }
        self.refresh_scheduled_composition();
    }

    fn note_install_receipt(&mut self, receipt: &ruviform_media_core::AppliedReceipt) {
        let Some(correlation) = receipt.correlation else {
            return;
        };
        let mut apply = None;
        if let Some(entry) = self
            .install_ledger
            .entries
            .iter_mut()
            .find(|entry| entry.record.correlation == correlation)
        {
            match receipt.status {
                ruviform_media_core::ApplyStatus::Pending => {
                    if matches!(
                        entry.record.lifecycle,
                        PlanInstallLifecycle::Queued | PlanInstallLifecycle::Prepared
                    ) {
                        entry.record.lifecycle = PlanInstallLifecycle::Scheduled;
                    }
                }
                ruviform_media_core::ApplyStatus::Applied => {
                    if entry.record.lifecycle != PlanInstallLifecycle::Applied {
                        entry.record.lifecycle = PlanInstallLifecycle::Applied;
                        entry.record.applied_frame = receipt.applied_frame;
                        apply = Some(entry.minted.clone());
                    }
                }
                ruviform_media_core::ApplyStatus::Rejected
                    if entry.record.lifecycle != PlanInstallLifecycle::Applied =>
                {
                    entry.record.lifecycle = PlanInstallLifecycle::Rejected;
                }
                _ => {}
            }
        }
        if let Some(minted) = apply {
            self.apply_minted_ledger(&minted);
        }
        self.refresh_scheduled_composition();
    }

    /// Lowers `writes` into one generation-tagged plan and stages it
    /// on the node: every `(target, event)` pair must resolve to a
    /// live binding **and** address the bound `param_id` — a write
    /// lowered for one target but addressed at another is refused as
    /// `param_mismatch` before anything is staged.
    ///
    /// On success transport `Play` is requested and the plan is
    /// installed for immediate delivery (`due_frames = 0`),
    /// previously scheduled ledger entries are marked `PlanReplaced`,
    /// and the new plan's addressable events enter the ledger as
    /// `Scheduled`. The `Play` request goes first so a `QueueFull` on
    /// `install_plan` can never leave an orphaned plan staged on the
    /// node — a queued `Play` is idempotent transport state, not a
    /// staged write.
    ///
    /// # Errors
    /// [`DispatchError::WriteRejected`] on binding resolution or
    /// param mismatch; [`DispatchError::Empty`] when `writes` is
    /// empty (staging an empty plan would still replace the live
    /// plan and `PlanReplaced`-drop its pending entries);
    /// [`DispatchError::PositionUnrepresentable`] when an event
    /// position cannot convert to the frame base;
    /// [`DispatchError::QueueFull`] when the node's bounded queue
    /// drops the staged message.
    pub fn dispatch(
        &mut self,
        writes: &[(ParameterTargetId, TimedParamEvent)],
    ) -> Result<Arc<TransportPlan<EventKind>>, DispatchError> {
        let writes: Vec<(
            ParameterTargetId,
            TimedParamEvent,
            Option<TransportGeneration>,
        )> = writes
            .iter()
            .map(|(target, event)| (*target, *event, None))
            .collect();
        self.dispatch_with_transport_generations(&writes)
    }

    /// [`Self::dispatch`] with an explicit optional transport-generation
    /// binding per parameter event. `None` uses the ordinary unbound
    /// builder path exactly as [`Self::dispatch`]; `Some(generation)` uses
    /// the upstream bound-event contract, so a transport discontinuity
    /// invalidates that one event instead of silently delivering it in a
    /// later position epoch.
    ///
    /// # Errors
    /// Same as [`Self::dispatch`].
    pub fn dispatch_with_transport_generations(
        &mut self,
        writes: &[(
            ParameterTargetId,
            TimedParamEvent,
            Option<TransportGeneration>,
        )],
    ) -> Result<Arc<TransportPlan<EventKind>>, DispatchError> {
        if writes.is_empty() {
            return Err(DispatchError::Empty);
        }
        let mut tokens = Vec::new();
        for (target, event, _) in writes {
            let binding = self.resolve_write(*target)?;
            if binding.param != event.event.param_id {
                return Err(DispatchError::WriteRejected {
                    means: "dispatch".into(),
                    rejection: "param_mismatch".into(),
                });
            }
            if let Some(token) = self.table.resolve_token(to_target_id(*target))
                && !tokens.contains(&token)
            {
                tokens.push(token);
            }
        }
        let mut builder = self.next_plan_builder();
        let mut seq = 0_u64;
        for (_, event, transport_generation) in writes {
            let result = if let Some(generation) = transport_generation {
                builder.bound_event(
                    event.position,
                    seq,
                    *generation,
                    EventKind::ParamValue(event.event),
                )
            } else {
                builder.event(event.position, seq, EventKind::ParamValue(event.event))
            };
            result.map_err(|_| DispatchError::PositionUnrepresentable)?;
            seq += 1;
        }
        // Merged plan (synvelis#623): the node's staged clip MIDI
        // rides in the same plan — the single-live-plan wholesale
        // replace would otherwise drop it on every param batch.
        // Params take the lower `source_sequence` values, so a
        // same-position param/MIDI pair orders param first.
        for (frame, midi) in &self.staged_midi {
            builder
                .event(
                    MediaTime::new(*frame, self.frame_base),
                    seq,
                    EventKind::Midi(*midi),
                )
                .map_err(|_| DispatchError::PositionUnrepresentable)?;
            seq += 1;
        }
        let plan = Arc::new(builder.build());
        self.install_plan(Arc::clone(&plan), Some(&tokens))?;
        self.last_plan_tokens = tokens;
        self.record_plan(&plan);
        self.last_plan = Some(Arc::clone(&plan));
        Ok(plan)
    }

    fn install_plan(
        &mut self,
        plan: Arc<TransportPlan<EventKind>>,
        writes: Option<&[ParamWriteToken]>,
    ) -> Result<(), DispatchError> {
        let tokens = writes.unwrap_or(&self.last_plan_tokens);
        let stamped = self.table.parameter_status(self.node).is_some()
            && plan
                .events
                .iter()
                .any(|event| matches!(event.payload, EventKind::ParamValue(_)));
        if stamped {
            for token in tokens {
                self.check_capability_not_revoked(token.capability_generation())?;
            }
        }
        if writes.is_some() {
            if stamped {
                self.table
                    .validate_plan(self.node, &plan, tokens)
                    .map_err(plan_rejected)?;
            }
            self.control
                .request(TransportCommand::Play, 0)
                .map_err(|_| DispatchError::QueueFull)?;
        }
        if stamped {
            self.table
                .install_validated_plan(&mut self.control, self.node, plan, 0, tokens)
                .map(|_| ())
                .map_err(|error| match error {
                    InstallValidatedPlanError::Validation(error) => plan_rejected(error),
                    InstallValidatedPlanError::Install(error) => install_rejected(error),
                    other => rejected("dispatch", other),
                })
        } else {
            self.control.install_plan(plan, 0).map_err(install_rejected)
        }
    }

    /// Stages `events` — `(engine frame, MidiEvent)` pairs — as the
    /// node's staged clip MIDI content and installs one
    /// generation-tagged [`TransportPlan`] of `EventKind::Midi`
    /// payloads on the node (TIM-02, issues #126/#623).
    ///
    /// The install path mirrors [`Self::dispatch`]: the plan is built
    /// through the node's verified `plan_builder` (attach-time frame
    /// base), minted under `next_generation`, staged with
    /// `install_plan(due = 0)`, previously scheduled ledger entries
    /// are marked `PlanReplaced`, and `last_plan` tracks the staged
    /// plan. `record_plan` registers only `ParamValue` events, so a
    /// MIDI plan records zero ledger entries — param observation is
    /// unaffected.
    ///
    /// On success `events` become [`Self::staged_midi`]: every later
    /// [`Self::dispatch`] merges them into the param batch's plan so
    /// the single live plan keeps carrying the clip content instead
    /// of being wiped by the next wholesale replace.
    ///
    /// Unlike [`Self::dispatch`] no `Play` is requested: `Play`
    /// re-anchors the node's transport position, and a bare `Play`
    /// after `Stop` would restart position at 0, diverging from the
    /// engine cursor the driver owns. Transport Play/Seek anchoring
    /// stays with `HeadlessDriver` (activation, `seek`,
    /// `resume_attached_transport`) or the consumer's explicit
    /// transport control seam (for app-owned routing, the boundary
    /// transport stage window). Standalone consumers start transport
    /// through [`Self::control`] themselves.
    ///
    /// The node's live plan is single — `install_plan` replaces it
    /// wholesale. The plan generation change is itself a transport
    /// discontinuity: the node releases sounding notes and chases
    /// the new plan's prefix before delivery resumes.
    ///
    /// # Errors
    /// [`DispatchError::Empty`] when `events` is empty (use
    /// [`Self::clear_midi_plan`] to drop staged content);
    /// [`DispatchError::PositionUnrepresentable`] when a frame
    /// cannot convert to the plan frame base;
    /// [`DispatchError::QueueFull`] when the node's bounded queue
    /// drops the staged install.
    pub fn dispatch_midi(
        &mut self,
        events: &[(i64, MidiEvent)],
    ) -> Result<Arc<TransportPlan<EventKind>>, DispatchError> {
        if events.is_empty() {
            return Err(DispatchError::Empty);
        }
        let preserved: Vec<_> = self
            .last_plan
            .iter()
            .flat_map(|plan| plan.events.iter().copied())
            .filter(|event| !matches!(event.payload, EventKind::Midi(_)))
            .collect();
        let mut builder = self.next_plan_builder();
        for event in &preserved {
            let result = if let Some(generation) = event.transport_generation {
                builder.bound_event(
                    event.position,
                    event.source_sequence,
                    generation,
                    event.payload,
                )
            } else {
                builder.event(event.position, event.source_sequence, event.payload)
            };
            result.map_err(|_| DispatchError::PositionUnrepresentable)?;
        }
        let mut seq = preserved
            .iter()
            .map(|event| event.source_sequence)
            .max()
            .map_or(0, |seq| seq.saturating_add(1));
        for (frame, midi) in events {
            builder
                .event(
                    MediaTime::new(*frame, self.frame_base),
                    seq,
                    EventKind::Midi(*midi),
                )
                .map_err(|_| DispatchError::PositionUnrepresentable)?;
            seq = seq.saturating_add(1);
        }
        let plan = Arc::new(builder.build());
        self.install_plan(Arc::clone(&plan), None)?;
        self.record_plan(&plan);
        self.last_plan = Some(Arc::clone(&plan));
        self.staged_midi = events.to_vec();
        Ok(plan)
    }

    /// Drops the node's staged clip MIDI content and installs a plan
    /// without MIDI events — the deliberate wholesale replace that
    /// releases sounding notes through the generation-change
    /// discontinuity (synvelis#623). Non-MIDI events already owned by
    /// the prior plan are preserved; only clip MIDI is cleared. The
    /// MIDI-free install is
    /// exactly the wipe [`Self::dispatch`]/[`Self::dispatch_midi`]
    /// guard against with [`DispatchError::Empty`], routed through
    /// an explicit API so it can never happen by accident.
    ///
    /// No `Play` is requested — same anchoring contract as
    /// [`Self::dispatch_midi`]. `staged_midi` clears only on a
    /// successful install: a `QueueFull` leaves both the node's
    /// live plan and the staged set untouched, so a retry — or the
    /// next [`Self::dispatch`] — still sees the real content.
    ///
    /// # Errors
    /// [`DispatchError::QueueFull`] when the node's bounded queue
    /// drops the staged install.
    pub fn clear_midi_plan(&mut self) -> Result<Arc<TransportPlan<EventKind>>, DispatchError> {
        let preserved: Vec<_> = self
            .last_plan
            .iter()
            .flat_map(|plan| plan.events.iter().copied())
            .filter(|event| !matches!(event.payload, EventKind::Midi(_)))
            .collect();
        let mut builder = self.next_plan_builder();
        for event in &preserved {
            let result = if let Some(generation) = event.transport_generation {
                builder.bound_event(
                    event.position,
                    event.source_sequence,
                    generation,
                    event.payload,
                )
            } else {
                builder.event(event.position, event.source_sequence, event.payload)
            };
            result.map_err(|_| DispatchError::PositionUnrepresentable)?;
        }
        let plan = Arc::new(builder.build());
        self.install_plan(Arc::clone(&plan), None)?;
        self.record_plan(&plan);
        self.last_plan = Some(Arc::clone(&plan));
        self.staged_midi.clear();
        Ok(plan)
    }

    /// Advances the observation ledger: projects `Scheduled` entries
    /// onto the physical call `[call_start, call_start + call_frames)`
    /// of `span` (`Dispatched`), applies drained node reports
    /// (faults/undeliverable spans → `Dropped`), and returns the
    /// latest observation per synvelis target. Projection always uses
    /// the plan staged by the last `dispatch` — there is no way to
    /// observe through a stale or foreign plan.
    ///
    /// The caller supplies the span/call window because the physical
    /// call partition lives inside the RT runtime — this method is the
    /// non-RT side observing what the node reported. Reports drain on
    /// every call (plan or not) — receipts/faults of transport-only
    /// controls must not fill the bounded channel.
    ///
    /// Report application order matters: install/control-time reports
    /// (`VaultExceeded`, `Fault`, stale-epoch and receipt traffic)
    /// apply **before** the projection so a plan the node never
    /// installed or a faulted scheduler cannot mint `Dispatched`
    /// entries — `VaultExceeded` drops only still-`Scheduled` entries,
    /// which an earlier projection would have wrongly promoted.
    /// Call-window reports (`UndeliverableSpan`, `EventScratchOverflow`,
    /// `EndpointError`) attribute to the call just projected — the
    /// latter two name "the most recently projected call" — so they
    /// apply after it.
    ///
    /// Projection is additionally gated on the scheduler's own
    /// receipts: the last [`NodeReport::Receipt`] in the drain reports
    /// the plan generation actually live on the node, and a mismatch
    /// with `last_plan` (a `install_plan` apply rejected inside the
    /// scheduler — e.g. `BudgetExceeded`) skips the projection
    /// instead of minting `Dispatched` for events the plugin never
    /// received.
    pub fn observe(
        &mut self,
        span: &TransportSpan,
        call_start: EngineFrame,
        call_frames: u32,
    ) -> Vec<(ParameterTargetId, ParamValueObservation)> {
        self.observe_cycle(span, call_start, call_frames)
            .observations
    }

    /// [`Self::observe`] plus the drained scheduler receipts — the
    /// PC-C3-05 trace adapter consumes both halves: observations for
    /// the `dispatched` stage and receipts for `scheduled`/`applied`.
    /// Drain order, the scheduler-generation projection gate and the
    /// report-application order are identical to [`Self::observe`].
    pub fn observe_cycle(
        &mut self,
        span: &TransportSpan,
        call_start: EngineFrame,
        call_frames: u32,
    ) -> DispatchCycle {
        let reports = self.control.drain_reports();
        let mut receipts = Vec::new();
        let mut scheduled_control = Vec::new();
        for report in &reports {
            match report {
                NodeReport::Receipt(receipt) => {
                    receipts.push(*receipt);
                    self.note_install_receipt(receipt);
                }
                NodeReport::ScheduledControlAccepted { group } => {
                    scheduled_control.push(ScheduledControlObservation::Accepted { group: *group });
                    self.note_scheduled_group_accepted();
                    self.ledger.apply_report(report);
                }
                NodeReport::ScheduledControlRejected {
                    group,
                    item,
                    kind,
                    correlation,
                    apply_at,
                } => {
                    scheduled_control.push(ScheduledControlObservation::Rejected {
                        group: *group,
                        item: *item,
                        kind: *kind,
                        correlation: *correlation,
                        apply_at: *apply_at,
                    });
                    self.note_scheduled_group_rejected(*correlation);
                    self.ledger.apply_report(report);
                }
                NodeReport::UndeliverableSpan { .. }
                | NodeReport::EventScratchOverflow
                | NodeReport::EndpointError { .. } => {}
                _ => {
                    self.ledger.apply_report(report);
                }
            }
        }
        // Applied/Rejected receipts carry the scheduler's live plan
        // generation. Requested/Pending receipts are pre-apply staging
        // evidence and can still carry the prior generation, so they
        // must never become projection truth. An install rejected at
        // apply time leaves the scheduler on the previous plan, so a
        // mismatch here proves `last_plan` never ran and projecting
        // through it would mint `Dispatched` for undelivered events.
        // Before the first receipt there is no mismatch evidence yet;
        // standalone/fabricated-span consumers retain the pre-existing
        // projection contract, while any drained scheduler truth gates it.
        if let Some(receipt) = receipts.iter().rev().find(|receipt| {
            matches!(
                receipt.status,
                ruviform_media_core::ApplyStatus::Applied
                    | ruviform_media_core::ApplyStatus::Rejected
            )
        }) {
            self.scheduler_gen = Some(receipt.plan_generation);
        }
        if let Some(plan) = self.last_plan.clone()
            && self
                .scheduler_gen
                .is_none_or(|live| live == plan.generation)
        {
            let mut projection_span = *span;
            if projection_span.ctx.plan_generation != plan.generation {
                // A same-callback scheduled install is proven by the
                // receipt drained above, but the caller-derived span was
                // necessarily snapshotted before that drain. Receipts are
                // the authoritative scheduler truth, so correct the plan
                // identity here instead of letting the first playing span
                // pass with the pre-install generation and strand every
                // newly installed event as permanently Scheduled.
                projection_span.ctx.plan_generation = plan.generation;
                projection_span.ctx.tempo_revision = plan.tempo_revision;
            }
            self.ledger
                .project_call(&plan, &projection_span, call_start, call_frames);
        }
        for report in &reports {
            if matches!(
                report,
                NodeReport::UndeliverableSpan { .. }
                    | NodeReport::EventScratchOverflow
                    | NodeReport::EndpointError { .. }
            ) {
                self.ledger.apply_report(report);
            }
        }
        DispatchCycle {
            observations: self
                .ledger
                .observations()
                .into_iter()
                .map(|(tid, obs)| (ParameterTargetId::new(u128::from(tid.0)), obs))
                .collect(),
            receipts,
            scheduled_control,
        }
    }

    /// Records a plugin-reported `value` for `target` in the ledger —
    /// the latest eligible `Scheduled`/`Dispatched` entry becomes
    /// [`DispatchStage::Reported`]. Returns `false` when no eligible
    /// entry exists or `target` is out of the bridge id range.
    /// Non-RT; visible via [`Self::observe`]/[`Self::observe_cycle`].
    pub fn record_reported(
        &mut self,
        target: ParameterTargetId,
        value: ruviform_plugin_core::ParamValue,
    ) -> bool {
        if !in_range(target) {
            return false;
        }
        self.ledger.record_reported(to_target_id(target), value)
    }

    /// Latest Reported ledger value for comparison with an independently
    /// qualified actual host readback. The ledger alone is not authority.
    pub(crate) fn latest_reported_observation(
        &self,
        target: ParameterTargetId,
    ) -> Option<ParamValueObservation> {
        if !in_range(target) {
            return None;
        }
        self.ledger
            .query(to_target_id(target))
            .filter(|observation| {
                observation.stage == DispatchStage::Reported && observation.value.is_some()
            })
    }

    /// Declares that no plugin→host reporting channel exists: every
    /// still-pending ledger entry moves to
    /// [`DispatchStage::Unavailable`] — the honest terminal stage.
    /// Non-RT; visible via [`Self::observe`]/[`Self::observe_cycle`].
    pub fn mark_reporting_unavailable(&mut self) {
        self.ledger.mark_reporting_unavailable();
    }

    /// The latest stage a target reached in the ledger, if tracked.
    ///
    /// `Dispatched` is a plan×span projection — "the call window
    /// covered the event" — not an endpoint acknowledgement. For
    /// plugin classes with no report channel, callers may finalize
    /// honesty via the ledger's `mark_reporting_unavailable`
    /// terminal (`Unavailable`) instead of leaving entries
    /// `Dispatched` forever.
    #[must_use]
    pub fn stage(&self, target: ParameterTargetId) -> Option<DispatchStage> {
        if !in_range(target) {
            return None;
        }
        self.ledger.query(to_target_id(target)).map(|obs| obs.stage)
    }
}

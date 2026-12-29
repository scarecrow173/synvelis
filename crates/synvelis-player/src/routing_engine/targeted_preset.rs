//! Preset preparation and replacement. Single-processor and retained
//! two-track builds verify the actual Dedicated endpoint before publication.

use super::{
    ActivationError, Arc, AudioFormat, BTreeMap, BTreeSet, BuildMode, CompiledPlan, FactoryError,
    GraphSpec, InstalledInfo, NodeContent, NodeId, NodeSpec, Ordering, PendingActivation,
    PlaybackBinding, PrecommitPublishError, PrepareOutcome, PreparedRouting, ProcessorBinding,
    ProcessorConnectRequest, ProcessorControl, ProcessorId, Project, ProjectRevision, Rc,
    RetainedConnection, RoutingActivationReceipt, RoutingActivationState, RoutingBuildKey,
    RoutingBuildRequestId, RoutingCompileRequest, RoutingEngine, RoutingFault, RoutingSourceMap,
    engine_format, lower_semantic_with_inputs, port_capability_generation, routing_fingerprint,
};
use crate::PresetAudioReadiness;
use crate::host::PluginReportDrain;
use crate::plugin_state::PluginStateEndpoint;
use ruviform_audio::typed::PreparedPlan;
use ruviform_audio_plugin_bridge::{
    EndpointDetachToken, NodeStatus, NodeStatusSnapshot, PluginNodeControl,
};
use ruviform_plugin_core::{
    LifecycleState, ParameterEnumerationStatus, ParameterSnapshot, PluginProvenance,
};
use ruviform_plugin_host::{
    HostCommand, HostReply, PluginHandle, PluginHost, QuiescedStateCapture, RunnerSharing,
};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
};

/// Non-RT evidence shared by the activation ledger and control dispatch.
/// The latest build receipt may belong to a different, refused attempt.
pub(crate) struct SplitPreset {
    pub(crate) generation: u64,
    pub(crate) processor: ProcessorId,
    pub(crate) endpoint: EndpointDetachToken,
    pub(crate) output: Cell<PresetAudioReadiness>,
    host: Rc<RefCell<PluginHost>>,
    handle: PluginHandle,
    completed_at_publish: u64,
    pub(super) progress: Cell<SplitProgress>,
    failure: Cell<Option<RoutingFault>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SplitProgress {
    Published,
    MasterCompleted,
    Active,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PresetStatus {
    Ready,
    AwaitingOutput,
    Unobserved,
    Failed,
}

// Independent vetoes only. Clean counters cannot show whether a child
// outcome reached its specific RT output horizon.
pub(crate) fn lossless_preset_audio(audio: &ruviform_plugin_host::AudioCounterSnapshot) -> bool {
    audio.dropped_submits == 0
        && audio.results_failed_observed == 0
        && audio.results_dropped == 0
        && audio.child_rejected_completions == 0
        && audio.terminal_inflight_abandoned == 0
}

impl SplitPreset {
    fn new(
        prepared: &PreparedRouting,
        host: &Rc<RefCell<PluginHost>>,
    ) -> Result<Self, RoutingFault> {
        let [replacement] = prepared.connections.as_slice() else {
            return Err(RoutingFault::SpeculativeMismatch);
        };
        let handle = replacement
            .state_handle
            .ok_or(RoutingFault::PluginUnavailable)?;
        let baseline = host
            .try_borrow()
            .map_err(|_| RoutingFault::SpeculativeMismatch)?
            .audio_counters(handle)
            .ok_or(RoutingFault::PluginUnavailable)?;
        // An older in-flight submission could otherwise supply the proof.
        if baseline.completed_blocks != baseline.submitted_blocks
            || !lossless_preset_audio(&baseline)
        {
            return Err(RoutingFault::PluginUnavailable);
        }
        Ok(Self {
            generation: prepared.generation,
            processor: replacement.processor,
            endpoint: replacement
                .attachment
                .as_ref()
                .ok_or(RoutingFault::PluginUnavailable)?
                .1,
            output: Cell::new(PresetAudioReadiness::Pending),
            host: Rc::clone(host),
            handle,
            completed_at_publish: baseline.completed_blocks,
            progress: Cell::new(SplitProgress::Published),
            failure: Cell::new(None),
        })
    }

    pub(crate) fn completed_generation(&self) -> Option<u64> {
        (self.progress.get() != SplitProgress::Published).then_some(self.generation)
    }

    pub(crate) fn confirmed(&self) -> bool {
        self.progress.get() == SplitProgress::Active
    }

    pub(crate) fn failed(&self) -> bool {
        self.failure.get().is_some()
    }

    pub(crate) fn fault(&self) -> Option<RoutingFault> {
        self.failure.get()
    }

    /// The node can enqueue its outcome while the master is still running.
    pub(super) fn covered_by(&self, completed_frames: u64) -> bool {
        matches!(self.output.get(), PresetAudioReadiness::Observed(call)
            if call.start.checked_add(u64::from(call.frames)).is_some_and(|end| end <= completed_frames))
    }

    /// Only the activation poll may pair the due output with the master fence.
    /// Other callers can revoke the surface immediately, but cannot
    /// release history, reuse the graph or deliver writes ahead of it.
    pub(crate) fn control_status(&self) -> PresetStatus {
        if self.failed() {
            return PresetStatus::Failed;
        }
        match self.status() {
            PresetStatus::Ready if !self.confirmed() => PresetStatus::AwaitingOutput,
            status => status,
        }
    }

    pub(super) fn status(&self) -> PresetStatus {
        // Retirement borrows this host exclusively. Defer that fence on
        // contention, including when an earlier poll already observed failure.
        let Ok(host) = self.host.try_borrow_mut() else {
            return PresetStatus::Unobserved;
        };
        if self.failed() {
            return PresetStatus::Failed;
        }
        let health = self.sample(&host);
        if health == PresetStatus::Failed {
            self.failure.set(Some(RoutingFault::PluginUnavailable));
            return health;
        }
        match self.output.get() {
            PresetAudioReadiness::Failed(_) => {
                self.failure
                    .set(Some(RoutingFault::PresetOutputUnavailable));
                PresetStatus::Failed
            }
            PresetAudioReadiness::Pending if health == PresetStatus::Ready => {
                PresetStatus::AwaitingOutput
            }
            _ => health,
        }
    }

    fn sample(&self, host: &PluginHost) -> PresetStatus {
        let Some(audio) = host.audio_counters(self.handle) else {
            return PresetStatus::Failed;
        };
        if audio.completed_blocks < self.completed_at_publish
            || audio.child_rejected_completions != 0
            || (!self.confirmed() && !lossless_preset_audio(&audio))
        {
            return PresetStatus::Failed;
        }
        // The SDK counts a flagged reply as completed before incrementing
        // the rejection count under its demux lock. Reacquire that lock
        // after seeing the first completion before accepting its evidence.
        let replied = audio.completed_blocks > self.completed_at_publish;
        if replied
            && !self.confirmed()
            && host.audio_counters(self.handle).is_none_or(|a| {
                a.completed_blocks < audio.completed_blocks || !lossless_preset_audio(&a)
            })
        {
            return PresetStatus::Failed;
        }
        match host.lifecycle_state(self.handle) {
            Some(LifecycleState::Processing) if replied => PresetStatus::Ready,
            Some(LifecycleState::Processing) => PresetStatus::AwaitingOutput,
            None | Some(LifecycleState::Failed | LifecycleState::Destroyed) => PresetStatus::Failed,
            _ => PresetStatus::Unobserved,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ReuseRefusal {
    Boundary,
    Source,
    Topology,
    DelayOrLatency,
    ActualHost,
    Candidate(crate::ProcessorConnectError),
    Compile,
}

impl ReuseRefusal {
    pub(crate) const fn fault(&self) -> RoutingFault {
        match self {
            Self::Boundary => RoutingFault::SpeculativeMismatch,
            Self::Source => RoutingFault::MissingSource,
            Self::Topology => RoutingFault::BadSourceMap,
            Self::DelayOrLatency => RoutingFault::UnsupportedFormatOrTimeMap,
            Self::ActualHost | Self::Candidate(_) => RoutingFault::PluginUnavailable,
            Self::Compile => RoutingFault::InvalidRouting,
        }
    }
}

#[derive(Debug)]
pub(crate) enum ReusePublishError<E> {
    Proof(ReuseRefusal),
    Activation(ActivationError),
    Precommit(E),
}

impl<E: std::fmt::Display> std::fmt::Display for ReusePublishError<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Proof(reason) => write!(f, "retention proof: {reason:?}"),
            Self::Activation(error) => std::fmt::Display::fmt(error, f),
            Self::Precommit(error) => write!(f, "precommit: {error}"),
        }
    }
}

// A snapshot can only be minted from the actual non-RT control allocation.
// It is not a caller-supplied clock or merely a matching semantic ID.
pub(crate) struct VendedAttachment {
    pub(crate) processor: ProcessorId,
    pub(crate) node: NodeId,
    allocation: Arc<NodeStatus>,
    endpoint: EndpointDetachToken,
    status: NodeStatusSnapshot,
}

impl VendedAttachment {
    fn matches(&self, connection: &RetainedConnection) -> bool {
        connection.processor == self.processor
            && connection.node == self.node
            && connection
                .attachment
                .as_ref()
                .is_some_and(|(allocation, token)| {
                    *token == self.endpoint && allocation.ptr_eq(&Arc::downgrade(&self.allocation))
                })
    }

    pub(crate) fn from_control(
        processor: ProcessorId,
        node: NodeId,
        control: &PluginNodeControl,
    ) -> Option<Self> {
        Some(Self {
            processor,
            node,
            allocation: Arc::clone(control.status()),
            endpoint: control.endpoint_detach_token()?,
            status: control.status().snapshot(),
        })
    }
}

fn attached_snapshot(
    connection: &RetainedConnection,
    vended: Option<&VendedAttachment>,
) -> Result<(EndpointDetachToken, NodeStatusSnapshot), ReuseRefusal> {
    let local;
    let observed = match (connection.control.as_ref(), vended) {
        (Some(control), None) => {
            local = VendedAttachment::from_control(connection.processor, connection.node, control)
                .ok_or(ReuseRefusal::ActualHost)?;
            &local
        }
        (None, Some(vended)) => vended,
        _ => return Err(ReuseRefusal::Boundary),
    };
    if !observed.matches(connection) || observed.allocation.snapshot() != observed.status {
        return Err(ReuseRefusal::ActualHost);
    }
    Ok((observed.endpoint, observed.status))
}

#[derive(Debug, PartialEq)]
struct AttachmentWitness {
    processor: ProcessorId,
    node: NodeId,
    handle: PluginHandle,
    endpoint: EndpointDetachToken,
    provenance: Option<Box<PluginProvenance>>,
    parameters: ParameterSnapshot,
    status: NodeStatusSnapshot,
}

struct PriorWitness {
    generation: u64,
    cursor: u64,
    processed: u64,
    attachments: Vec<AttachmentWitness>,
}

pub(crate) struct TargetedPrepared {
    current: Project,
    candidate: Project,
    media_root: PathBuf,
    previous_revision: ProjectRevision,
    revision: ProjectRevision,
    request_id: RoutingBuildRequestId,
    key: RoutingBuildKey,
    host_generation: u64,
    prior: PriorWitness,
    source_map: RoutingSourceMap,
    spec: GraphSpec,
    compiled: CompiledPlan,
    target: RetainedConnection,
}

impl TargetedPrepared {
    pub(crate) const fn source_map(&self) -> &RoutingSourceMap {
        &self.source_map
    }
    pub(crate) fn take_target_control(
        &mut self,
        engine: &RoutingEngine,
    ) -> Option<ProcessorControl> {
        self.target
            .take_control(&*engine.host, engine.engine.sample_rate)
    }
}

impl RoutingEngine {
    // The host is thread-affine and restoring a Dedicated child can span
    // many callbacks. Lend only the Send, non-RT retirement and prefetch
    // owners for that interval. Scope exit joins before graph compilation.
    pub(super) fn connect_split_preset(
        &mut self,
        request: ProcessorConnectRequest,
        state: Option<&synvelis_project::preset_state::PluginPresetStateRef>,
    ) -> Result<super::ProcessorConnection, RoutingFault> {
        use std::{sync::mpsc, thread, time::Duration};

        let graph = &mut self.graph;
        let bindings = &self.bindings;
        let producers = &mut self.producers;
        #[cfg(feature = "binding-replay-test")]
        let (processed, serviced) = (&self.processed_frames, &self.preset_serviced_frames);
        thread::scope(|scope| {
            let (stop, done) = mpsc::channel::<()>();
            thread::Builder::new()
                .name("preset-playback".into())
                .spawn_scoped(scope, move || {
                    loop {
                        #[cfg(feature = "binding-replay-test")]
                        let through = processed.load(Ordering::Relaxed);
                        graph.collect();
                        Self::pump_producers(bindings, producers);
                        #[cfg(feature = "binding-replay-test")]
                        serviced.store(through, Ordering::Release);
                        if !matches!(
                            done.recv_timeout(Duration::from_millis(1)),
                            Err(mpsc::RecvTimeoutError::Timeout)
                        ) {
                            break;
                        }
                    }
                })
                .map_err(|_| RoutingFault::CompileResourceExceeded)?;
            let result = self.host.connect_with_preset_state(request, state);
            drop(stop);
            result.map_err(crate::ProcessorConnectError::fault)
        })
    }
}

impl super::RoutingControl {
    /// Last completed callback cursor sampled before the non-RT restore
    /// worker collected retired guards and refilled the old playbacks.
    #[cfg(feature = "binding-replay-test")]
    #[doc(hidden)]
    #[must_use]
    pub fn preset_serviced_frames_for_test(&self) -> Arc<std::sync::atomic::AtomicU64> {
        Arc::clone(&self.engine.preset_serviced_frames)
    }

    /// Compile and verify an isolated single-processor preset while the
    /// callback keeps its published plan. The returned generation identifies
    /// a discarded build. It cannot be published or used as a receipt.
    ///
    /// # Errors
    /// Rejects stale activation, preparation failures and incompatible
    /// control, attachment, playback or plan geometry.
    #[doc(hidden)]
    pub fn check_split_preset(
        &mut self,
        dispatch: &mut crate::RoutingControlDispatch,
        request: &RoutingCompileRequest,
        candidate: &Project,
        deps: super::RoutingDeps<'_>,
        previous: PluginStateEndpoint,
        host: &Rc<RefCell<PluginHost>>,
    ) -> Result<u64, RoutingFault> {
        let mut prepared =
            self.prepare_split_preset(dispatch, request, candidate, deps, previous)?;
        let engine = &self.engine;
        dispatch.check_split_preset_surface(engine, &mut prepared, candidate, previous, host)?;
        if !engine.matches_published_generation(
            prepared.base_generation,
            prepared.host_capability_generation,
        ) {
            return Err(RoutingFault::SpeculativeMismatch);
        }
        Ok(prepared.generation)
    }

    fn prepare_split_preset(
        &mut self,
        dispatch: &crate::RoutingControlDispatch,
        request: &RoutingCompileRequest,
        candidate: &Project,
        deps: super::RoutingDeps<'_>,
        previous: PluginStateEndpoint,
    ) -> Result<Box<PreparedRouting>, RoutingFault> {
        let engine = &mut self.engine;
        let generation = dispatch
            .generation()
            .ok_or(RoutingFault::SpeculativeMismatch)?;
        let capability = engine.host.capability_generation();
        if !engine.matches_published_generation(generation, capability)
            || !matches!(engine.receipt().map(|r| &r.state),
                Some(RoutingActivationState::Active { generation: active, .. }) if *active == generation)
            || candidate.routing.processors.len() != 1
            // Live v1 retains a static playback cursor. MIDI clip plans
            // (including source-local notes and SMPTE imports) would need
            // reconciliation across the switch before they could sound.
            || !candidate.notes.is_empty()
            || !candidate.midi_sources.is_empty()
            || !candidate.smpte_smf_clips.is_empty()
            || candidate
                .plugin_instances
                .instances
                .get(&previous.processor)
                .is_none_or(|instance| instance.authored_state.is_none())
            || request.mode != BuildMode::Realtime
            || !deps.inputs.is_empty()
            || !engine.inputs.is_empty()
        {
            return Err(RoutingFault::SpeculativeMismatch);
        }

        // Keep speculative diagnostics local. Failure consumes a generation,
        // but must leave the previous Active receipt available for retry.
        let active = engine.ledger.receipt.take();
        let planned = engine.ledger.planned_generation;
        let result = engine.prepare_inner(
            request,
            candidate,
            request.expected_project_revision,
            deps,
            true,
        );
        engine.ledger.receipt = active;
        engine.ledger.planned_generation = planned;
        let super::RoutingPrepare::Built(prepared) = result? else {
            return Err(RoutingFault::SpeculativeMismatch);
        };
        if !engine.matches_published_generation(generation, capability) {
            return Err(RoutingFault::SpeculativeMismatch);
        }
        Ok(prepared)
    }

    /// Replace the only plugin of a playing, static graph. The callback
    /// keeps each clip consumer and its producer across the switch.
    /// The caller commits the prepared history edge inside the reservation.
    /// Success is Published only. Sample the new node's process outcomes
    /// and poll for the completed master block covering its first due output.
    /// Continue sampling through playback and draining the ordinary process
    /// reports. A later miss revokes control until the graph is rebuilt.
    /// Live v1 accepts static playback only. Source-local notes, MIDI
    /// sources and SMPTE clips are refused before candidate preparation.
    ///
    /// # Errors
    /// Refuses changed owners, incompatible candidates, command saturation
    /// and a rejected history transaction before publishing any new input.
    #[doc(hidden)]
    #[expect(
        clippy::too_many_arguments,
        reason = "One exclusive graph, dispatch and history transaction"
    )]
    pub fn publish_split_preset<E>(
        &mut self,
        dispatch: &mut crate::RoutingControlDispatch,
        request: &RoutingCompileRequest,
        candidate: &Project,
        deps: super::RoutingDeps<'_>,
        previous: PluginStateEndpoint,
        host: &Rc<RefCell<PluginHost>>,
        precommit: impl FnOnce() -> Result<(), E>,
    ) -> Result<RoutingActivationReceipt, super::RoutingPrecommitError<E>> {
        use super::RoutingPrecommitError;
        if !candidate.baked_automation.is_empty()
            || !candidate.frozen_tracks.is_empty()
            || !self.engine.graph.published_plan().delays.is_empty()
            || !self
                .engine
                .graph
                .published_plan()
                .feedback
                .reports
                .is_empty()
        {
            return Err(RoutingPrecommitError::Routing(
                RoutingFault::SpeculativeMismatch,
            ));
        }
        dispatch
            .check_live_preset_source(self.engine.rt_status().active_generation, previous, host)
            .map_err(RoutingPrecommitError::Routing)?;
        self.engine.collect();
        let prepared = self
            .prepare_split_preset(dispatch, request, candidate, deps, previous)
            .map_err(RoutingPrecommitError::Routing)?;
        let replacement =
            Rc::new(SplitPreset::new(&prepared, host).map_err(RoutingPrecommitError::Routing)?);
        let engine = &mut self.engine;
        engine.collect();
        if engine.rt_status().fault_flags != 0 {
            return Err(RoutingPrecommitError::Routing(
                RoutingFault::SpeculativeMismatch,
            ));
        }
        let active = engine.ledger.receipt.take();
        let planned = engine
            .ledger
            .planned_generation
            .replace(prepared.generation);
        let result = dispatch.publish_single_preset(
            engine,
            *prepared,
            candidate,
            request.expected_project_revision,
            previous,
            host,
            precommit,
        );
        if result.is_err() {
            engine.ledger.receipt = active;
            engine.ledger.planned_generation = planned;
        } else {
            engine.ledger.split_preset = Some(Rc::clone(&replacement));
            dispatch.split_preset = Some(replacement);
        }
        result
    }
}

impl PreparedRouting {
    pub(crate) fn take_preset_control(
        &mut self,
        engine: &RoutingEngine,
        previous: PluginStateEndpoint,
        old_control: &VendedAttachment,
    ) -> Result<ProcessorControl, RoutingFault> {
        if engine.rt_status().active_generation != self.base_generation {
            return Err(RoutingFault::SpeculativeMismatch);
        }
        let Some([old]) = engine
            .connections
            .get(&self.base_generation)
            .map(Vec::as_slice)
        else {
            return Err(RoutingFault::Superseded);
        };
        // A callback can advance the old node's counters at any time.
        // Only the stopped owner can attest a stationary snapshot.
        let attached = if engine.rt.is_some() {
            attached_snapshot(old, Some(old_control)).is_ok()
        } else {
            old.control.is_none() && old_control.matches(old)
        };
        if old.state_handle != Some(previous.handle)
            || old.processor != previous.processor
            || !attached
            || !self.has_isolated_preset_target(previous.processor, previous.handle)
        {
            return Err(RoutingFault::PluginUnavailable);
        }
        if self.playback_digests != engine.playback_digests
            || !exact_playbacks(&engine.bindings, &self.playbacks)
        {
            return Err(RoutingFault::MissingSource);
        }
        if !engine
            .published_spec
            .as_ref()
            .is_some_and(|prior| exact_spec(prior, &self.spec))
            || !exact_plan_geometry(engine.graph.published_plan(), &self.compiled.plan)
        {
            return Err(RoutingFault::UnsupportedFormatOrTimeMap);
        }
        // Split preparation never predicts the future callback cursor.
        // Only the unplayed manual candidate may move. Its producer still has
        // the initial source-start request queued by stage_playbacks.
        if engine.rt.is_some() && engine.cursor() != 0 {
            for (index, binding) in self.playbacks.iter().enumerate() {
                let frame = binding
                    .window
                    .seek_target(engine.cursor())
                    .ok_or(RoutingFault::UnsupportedFormatOrTimeMap)?;
                self.handles[index]
                    .seek_discard_pending(frame)
                    .map_err(|_| RoutingFault::MissingSource)?;
                self.seek_nonces[index].fetch_add(1, Ordering::Relaxed);
            }
        }
        self.connections[0]
            .take_control(&*engine.host, engine.engine.sample_rate)
            .ok_or(RoutingFault::PluginUnavailable)
    }

    pub(crate) fn check_preset_control(
        &self,
        engine: &RoutingEngine,
        host: &Rc<RefCell<PluginHost>>,
        state: &synvelis_project::preset_state::PluginPresetStateRef,
        control: &VendedAttachment,
    ) -> Result<ParameterSnapshot, RoutingFault> {
        let [connection] = self.connections.as_slice() else {
            return Err(RoutingFault::PluginUnavailable);
        };
        engine
            .checked_preset_parameters(connection, host, state, Some(control))
            .map_err(|reason| reason.fault())
    }
}

pub(crate) fn project_scope(current: &Project, target: ProcessorId) -> bool {
    if current.validate_references().is_err()
        || current.tracks.len() != 2
        || current.clips.len() != 2
        || current.routing.processors.len() != 2
        || current.plugin_instances.instances.len() != 2
        || current.routing.buses.len() != 1
        || current.routing.strips.len() != 3
        || !current.routing.sends.is_empty()
        || current.routing.connections.len() != 2
        || !current.control.lanes.is_empty()
        || !current.control.sources.is_empty()
        || !current.control.assignments.is_empty()
        || !current.baked_automation.is_empty()
        || !current.frozen_tracks.is_empty()
        || !current.smpte_smf_clips.is_empty()
        || !current.notes.is_empty()
    {
        return false;
    }
    independent_pair(current, target)
}

pub(crate) fn exact_pair(current: &Project, candidate: &Project, target: ProcessorId) -> bool {
    if candidate.validate_references().is_err() || !project_scope(current, target) {
        return false;
    }
    let Some(before) = current.plugin_instances.instances.get(&target) else {
        return false;
    };
    let Some(after) = candidate.plugin_instances.instances.get(&target) else {
        return false;
    };
    if after.authored_state.is_none() || after.authored_state == before.authored_state {
        return false;
    }
    let mut normalized = candidate.clone();
    normalized
        .plugin_instances
        .instances
        .get_mut(&target)
        .unwrap()
        .authored_state
        .clone_from(&before.authored_state);
    normalized == *current
}

pub(crate) fn independent_pair(current: &Project, target: ProcessorId) -> bool {
    let routing = &current.routing;
    let Some(master) = routing.buses.get(&routing.master) else {
        return false;
    };
    let Some(master_strip) = routing.strips.get(&master.strip) else {
        return false;
    };
    if !routing
        .chains
        .get(&master_strip.chain)
        .is_some_and(|chain| chain.processors.is_empty())
    {
        return false;
    }
    let mut independent = BTreeSet::new();
    for track in current.tracks.values() {
        let Some(strip) = routing.strip_of_track(track.id) else {
            return false;
        };
        let Some(chain) = routing.chains.get(&strip.chain) else {
            return false;
        };
        let [processor] = chain.processors.as_slice() else {
            return false;
        };
        if !independent.insert(*processor)
            || !routing.processors.get(processor).is_some_and(|row| {
                matches!(&row.binding, ProcessorBinding::Resolved(_)) && row.port_ids.len() == 2
            })
        {
            return false;
        }
        let [lane_id] = track.lane_ids.as_slice() else {
            return false;
        };
        let Some(lane) = current.lanes.get(lane_id) else {
            return false;
        };
        let [clip_id] = lane.clip_ids.as_slice() else {
            return false;
        };
        let Some(clip) = current.clips.get(clip_id) else {
            return false;
        };
        if clip.muted
            || !current.sources.contains_key(&clip.source_id)
            || !matches!(
                &clip.playback.mapping,
                synvelis_project::PlaybackMapping::Natural
            )
        {
            return false;
        }
        if routing
            .connections
            .values()
            .filter(|route| {
                route.kind == synvelis_project::ConnectionKind::Main
                    && route.enabled
                    && route.channel_map.is_none()
                    && strip.port_ids.contains(&route.source)
                    && master_strip.port_ids.contains(&route.destination)
            })
            .count()
            != 1
        {
            return false;
        }
    }
    independent.len() == 2 && independent.contains(&target)
}

fn exact_spec(a: &GraphSpec, b: &GraphSpec) -> bool {
    a.nodes().len() == b.nodes().len()
        && a.connections().len() == b.connections().len()
        && a.nodes().iter().zip(b.nodes()).all(|(a, b)| {
            a.id() == b.id()
                && a.kind() == b.kind()
                && a.ports().len() == b.ports().len()
                && a.ports().iter().zip(b.ports()).all(|(a, b)| {
                    a.id() == b.id()
                        && a.owner() == b.owner()
                        && a.direction() == b.direction()
                        && a.role() == b.role()
                        && a.format() == b.format()
                        && a.multiplicity() == b.multiplicity()
                        && a.capabilities() == b.capabilities()
                        && a.availability() == b.availability()
                        && a.activation() == b.activation()
                })
        })
        && a.connections().iter().zip(b.connections()).all(|(a, b)| {
            a.id() == b.id()
                && a.from() == b.from()
                && a.to() == b.to()
                && a.delay() == b.delay()
                && a.channel_map() == b.channel_map()
        })
}

fn exact_zero_delay_plan(a: &PreparedPlan, b: &PreparedPlan) -> bool {
    a.delays.is_empty() && b.delays.is_empty() && exact_plan_geometry(a, b)
}

fn exact_plan_geometry(a: &PreparedPlan, b: &PreparedPlan) -> bool {
    a.delays.len() == b.delays.len()
        && a.delays
            .iter()
            .zip(&b.delays)
            .all(|(a, b)| a.channels == b.channels && a.delay == b.delay)
        && a.total_latency == b.total_latency
        && a.max_frames == b.max_frames
        && a.slots == b.slots
        && a.inputs == b.inputs
        && a.outputs == b.outputs
        && a.schedule.len() == b.schedule.len()
        && a.schedule.iter().zip(&b.schedule).all(|(a, b)| {
            a.node == b.node
                && a.pslot == b.pslot
                && a.own_latency == b.own_latency
                && a.latency_accum == b.latency_accum
                && a.outputs == b.outputs
                && a.inputs.len() == b.inputs.len()
                && a.inputs.iter().zip(&b.inputs).all(|(a, b)| {
                    a.port == b.port
                        && a.scratch == b.scratch
                        && a.edges.len() == b.edges.len()
                        && a.edges.iter().zip(&b.edges).all(|(a, b)| {
                            a.slot == b.slot
                                && a.map == b.map
                                && a.delay_line == b.delay_line
                                && a.delay_frames == b.delay_frames
                        })
                })
        })
}

fn exact_playbacks(a: &[PlaybackBinding], b: &[PlaybackBinding]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            matches!(a.content, NodeContent::Clip(_))
                && a.content == b.content
                && a.source_id == b.source_id
                && a.node_id == b.node_id
                && a.out_port == b.out_port
                && a.window == b.window
                && a.canonical == b.canonical
                && a.loop_window.is_none()
                && b.loop_window.is_none()
                && a.fade.is_none()
                && b.fade.is_none()
        })
}

/// Both selected capture and sibling reuse need an unbroken control history.
pub(crate) fn lossless_node(s: &NodeStatusSnapshot) -> bool {
    s.physical_calls > 0
        && [
            s.undeliverable_spans,
            s.endpoint_errors,
            s.event_scratch_overflows,
            s.control_overflows,
            s.report_overflows,
            s.outcome_overflows,
            s.transport_diagnostics_overflows,
            s.frame_ring_diagnostics_overflows,
            s.vault_overflows,
            s.plan_generation_conflicts,
            s.plan_retire_overflows,
            s.chunk_plan_retire_overflows,
            s.chase_overflows,
            s.ledger_overflows,
            s.stale_epoch_controls,
            s.event_merge_truncated,
            s.event_merge_ordering_overflow,
            s.event_merge_fail_safe_sacrificed,
            s.param_capability_invalidated_through,
            s.stale_param_events,
            s.param_stamp_conflicts,
            s.param_stamp_overflows,
            s.chunk_calls_rejected,
            s.chunk_vault_overflows,
            s.chunk_stale_segments,
            s.chunk_unsupported_domain_segments,
            s.chunk_unsupported_law_segments,
            s.chunk_unrepresentable_segments,
            s.chunk_degenerate_segments,
            s.chunk_unmaterializable_segments,
            s.chunk_capacity_dropped_segments,
            s.chunk_values_skipped,
        ]
        .iter()
        .all(|value| *value == 0)
}

fn retained_aliases(
    old: &[RetainedConnection],
    target: RetainedConnection,
) -> Result<Vec<RetainedConnection>, ReuseRefusal> {
    let target_id = target.processor;
    let mut pending_target = Some(target);
    let mut retained = Vec::with_capacity(old.len());
    for old in old {
        if old.processor == target_id {
            retained.push(pending_target.take().ok_or(ReuseRefusal::Boundary)?);
        } else {
            retained.push(RetainedConnection {
                processor: old.processor,
                node: old.node,
                lease: Rc::clone(&old.lease),
                attachment: old.attachment.clone(),
                control: None,
                state_handle: old.state_handle,
                plugin: old.plugin.clone(),
                boundary: old.boundary,
            });
        }
    }
    if pending_target.is_some() {
        return Err(ReuseRefusal::Boundary);
    }
    Ok(retained)
}

impl RoutingEngine {
    // The foundational path deliberately requires an *unvended* control
    // half for both owners. App's existing vended dispatch/ledger rebind
    // is not silently bypassed. Thus this owner alone is able to prove
    // that no external control/transport messages were queued.
    #[cfg(test)]
    fn prior_targeted_witness(
        &self,
        current: &Project,
        revision: ProjectRevision,
        host: &Rc<RefCell<PluginHost>>,
    ) -> Result<PriorWitness, ReuseRefusal> {
        self.prior_targeted_witness_with(current, revision, host, None, None)
    }

    fn prior_targeted_witness_with(
        &self,
        current: &Project,
        revision: ProjectRevision,
        host: &Rc<RefCell<PluginHost>>,
        vended: Option<&BTreeMap<ProcessorId, VendedAttachment>>,
        captured: Option<(ProcessorId, &QuiescedStateCapture)>,
    ) -> Result<PriorWitness, ReuseRefusal> {
        let generation = self.graph.generation();
        let Some(map) = &self.source_map else {
            return Err(ReuseRefusal::Boundary);
        };
        if !self.owns_stopped_rt()
            || self.ledger.pending.is_some()
            || self.ledger.last_good_generation != Some(generation)
            || generation == 0
            || self.graph.status().snapshot().active_generation != generation
            || !matches!(self.receipt().map(|r| &r.state),
                Some(RoutingActivationState::Active { generation: active, project_revision, .. })
                    if *active == generation && *project_revision == revision)
            || map.project_id != current.project_id
            || map.project_revision != revision
            || map.generation != generation
            || map.build_key.routing_fingerprint != routing_fingerprint(current)
            || map.build_key.capability_generation != port_capability_generation(current)
            || map.build_key.build_mode != BuildMode::Realtime
            || map.build_key.device_clock_epoch != self.epoch
            || self.ledger.published_host_capability_generation
                != Some(self.host.capability_generation())
            || !self.inputs.is_empty()
            || !self.probes.bindings().is_empty()
            || !self.probes.segments().is_empty()
            || !self.nonfinite_events.is_empty()
            || !self.nonfinite_retired.is_empty()
        {
            return Err(ReuseRefusal::Boundary);
        }
        if !self.graph.published_plan().delays.is_empty() {
            return Err(ReuseRefusal::DelayOrLatency);
        }
        let old = self
            .connections
            .get(&generation)
            .ok_or(ReuseRefusal::Boundary)?;
        if old.len() != 2 || self.connections.len() != 1 {
            return Err(ReuseRefusal::Boundary);
        }
        if vended.is_some_and(|owners| owners.len() != old.len()) {
            return Err(ReuseRefusal::Boundary);
        }
        let attachments = old
            .iter()
            .map(|c| {
                self.attachment_witness(
                    c,
                    host,
                    vended.and_then(|owners| owners.get(&c.processor)),
                    captured
                        .filter(|(processor, _)| *processor == c.processor)
                        .map(|(_, capture)| capture),
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(PriorWitness {
            generation,
            cursor: self.cursor,
            processed: self.processed_frames.load(Ordering::Relaxed),
            attachments,
        })
    }

    fn attachment_witness(
        &self,
        connection: &RetainedConnection,
        host: &Rc<RefCell<PluginHost>>,
        vended: Option<&VendedAttachment>,
        captured: Option<&QuiescedStateCapture>,
    ) -> Result<AttachmentWitness, ReuseRefusal> {
        let source = PluginReportDrain::new(Rc::clone(host));
        let handle = connection.state_handle.ok_or(ReuseRefusal::ActualHost)?;
        let (endpoint, status) = attached_snapshot(connection, vended)?;
        if !lossless_node(&status) || connection.boundary.is_some() {
            return Err(ReuseRefusal::Boundary);
        }
        let parameter_endpoint = self
            .host
            .parameter_snapshot_endpoint(handle)
            .ok_or(ReuseRefusal::ActualHost)?;
        if !parameter_endpoint.is_report_source(&source, handle) {
            return Err(ReuseRefusal::ActualHost);
        }
        let mut host = host
            .try_borrow_mut()
            .map_err(|_| ReuseRefusal::ActualHost)?;
        if host.lifecycle_state(handle) != Some(LifecycleState::Processing)
            || !matches!(
                host.runner_sharing(handle),
                Ok(RunnerSharing::Dedicated | RunnerSharing::Bundled { .. })
            )
        {
            return Err(ReuseRefusal::ActualHost);
        }
        // The opaque HostQuiesced capture invalidates on *any* ordinary
        // target command, even a registry/provenance query. Revalidate only
        // that actual current capture for the selected predecessor. The
        // unvended private foundation never claimed such a capture.
        let (provenance, parameters) = if let Some(capture) = captured {
            if capture.proof().endpoint() != endpoint
                || !host
                    .revalidate_quiesced_capture(handle, capture.proof())
                    .map_err(|_| ReuseRefusal::ActualHost)?
            {
                return Err(ReuseRefusal::ActualHost);
            }
            (None, capture.parameters().clone())
        } else {
            let HostReply::Provenance { provenance } = host
                .execute(HostCommand::QueryProvenance { handle })
                .map_err(|_| ReuseRefusal::ActualHost)?
            else {
                return Err(ReuseRefusal::ActualHost);
            };
            let HostReply::ParameterSnapshot {
                status: ParameterEnumerationStatus::Current(parameters),
            } = host
                .execute(HostCommand::GetParameterSnapshot { handle })
                .map_err(|_| ReuseRefusal::ActualHost)?
            else {
                return Err(ReuseRefusal::ActualHost);
            };
            (Some(provenance), parameters)
        };
        Ok(AttachmentWitness {
            processor: connection.processor,
            node: connection.node,
            handle,
            endpoint,
            provenance,
            parameters,
            status,
        })
    }

    #[cfg(test)]
    #[expect(clippy::too_many_arguments)]
    fn prepare_targeted_preset(
        &mut self,
        request: &RoutingCompileRequest,
        current: &Project,
        previous_revision: ProjectRevision,
        candidate: &Project,
        target: ProcessorId,
        media_root: &Path,
        host: &Rc<RefCell<PluginHost>>,
    ) -> Result<TargetedPrepared, ReuseRefusal> {
        self.prepare_targeted_preset_with(
            request,
            current,
            previous_revision,
            candidate,
            target,
            media_root,
            host,
            None,
            None,
        )
    }

    #[expect(clippy::too_many_lines, clippy::too_many_arguments)] // Explicit finite owner/geometry/source/one-target proof.
    pub(crate) fn prepare_targeted_preset_with(
        &mut self,
        request: &RoutingCompileRequest,
        current: &Project,
        previous_revision: ProjectRevision,
        candidate: &Project,
        target: ProcessorId,
        media_root: &Path,
        host: &Rc<RefCell<PluginHost>>,
        vended: Option<&BTreeMap<ProcessorId, VendedAttachment>>,
        captured: Option<&QuiescedStateCapture>,
    ) -> Result<TargetedPrepared, ReuseRefusal> {
        if vended.is_some() != captured.is_some()
            || request.mode != BuildMode::Realtime
            || previous_revision.0.checked_add(1) != Some(request.expected_project_revision.0)
            || request.runtime_instance != self.instance
            || request.device_clock_epoch != self.epoch
            || self.engine.block_frames > request.resource_budget.max_frames
            || !exact_pair(current, candidate, target)
        {
            return Err(ReuseRefusal::Boundary);
        }
        let prior = self.prior_targeted_witness_with(
            current,
            previous_revision,
            host,
            vended,
            captured.map(|capture| (target, capture)),
        )?;
        let old_map = self.source_map.as_ref().ok_or(ReuseRefusal::Boundary)?;
        let mut key = old_map.build_key.clone();
        key.project_revision = request.expected_project_revision;
        key.routing_fingerprint = routing_fingerprint(candidate);
        if self.playback_digests.len() != 2
            || self.bindings.len() != 2
            || self.producers.len() != 2
            || self.handles.len() != 2
            || self.seek_nonces.len() != 2
            || self.drain_nonces.len() != 2
            || self.stats.len() != 2
        {
            return Err(ReuseRefusal::Source);
        }
        let formats = self.verify_targeted_sources(current, media_root)?;
        let canonical_of = |id| formats.get(&id).copied();
        let generation = self.generation;
        self.generation = self
            .generation
            .checked_add(1)
            .ok_or(ReuseRefusal::Boundary)?;
        let lowered = lower_semantic_with_inputs(
            candidate,
            &canonical_of,
            &self.engine,
            &key,
            generation,
            &request.resource_budget,
            &[],
        )
        .map_err(|_| ReuseRefusal::Topology)?;
        if !lowered.skipped.is_empty()
            || !lowered.inputs.is_empty()
            || Some(lowered.device_in) != self.device_in
            || !exact_playbacks(&self.bindings, &lowered.playbacks)
            || !self
                .published_spec
                .as_ref()
                .is_some_and(|old| exact_spec(old, &lowered.spec))
        {
            return Err(ReuseRefusal::Topology);
        }
        let mut normalized = old_map.clone();
        normalized.project_revision = key.project_revision;
        normalized.build_key = key.clone();
        normalized.generation = generation;
        if normalized != lowered.source_map {
            return Err(ReuseRefusal::Topology);
        }
        let witness = prior
            .attachments
            .iter()
            .find(|a| a.processor == target)
            .ok_or(ReuseRefusal::Boundary)?;
        let semantic = candidate
            .routing
            .processors
            .get(&target)
            .ok_or(ReuseRefusal::Topology)?;
        let ports = semantic
            .port_ids
            .iter()
            .map(|id| candidate.routing.ports.get(id).cloned())
            .collect::<Option<Vec<_>>>()
            .ok_or(ReuseRefusal::Topology)?;
        let target_node = witness.node;
        let connect = ProcessorConnectRequest {
            processor: semantic.clone(),
            ports,
            mode: BuildMode::Realtime,
            generation,
            node: target_node,
            port_format: engine_format(&self.engine),
            max_frames: u32::try_from(self.engine.block_frames)
                .map_err(|_| ReuseRefusal::Topology)?,
        };
        let host_generation = self.host.capability_generation();
        if self.host.boundary_attach(&connect).is_some() {
            return Err(ReuseRefusal::Boundary);
        }
        let state = candidate
            .plugin_instances
            .instances
            .get(&target)
            .and_then(|owner| owner.authored_state.as_ref())
            .ok_or(ReuseRefusal::Boundary)?;
        let mut pending = BTreeMap::new();
        let mut new_connections = Vec::new();
        let connection = self
            .host
            .connect_with_preset_state(connect, Some(state))
            .map_err(ReuseRefusal::Candidate)?;
        Self::retain_connection(
            &mut pending,
            &mut new_connections,
            target,
            target_node,
            connection,
            Self::connect_plugin_identity(&semantic.binding),
            None,
        );
        let [target_connection]: [RetainedConnection; 1] = new_connections
            .try_into()
            .map_err(|_| ReuseRefusal::ActualHost)?;
        self.check_targeted_new(&target_connection, &prior, host, state, None)?;
        let validated = ruviform_graph::Validator::validate(&lowered.spec)
            .map_err(|_| ReuseRefusal::Topology)?;
        let mut factory = |node: &NodeSpec,
                           existing: Option<&InstalledInfo>|
         -> Result<PrepareOutcome, FactoryError> {
            if node.id() == target_node {
                pending
                    .remove(&node.id())
                    .map(PrepareOutcome::New)
                    .ok_or_else(|| FactoryError("missing isolated target".into()))
            } else if existing.is_some() {
                Ok(PrepareOutcome::Reuse)
            } else if node.kind() != ruviform_graph::NodeKind::Processor {
                Ok(PrepareOutcome::Boundary)
            } else {
                Err(FactoryError("unknown retained node".into()))
            }
        };
        let compiled = self
            .compiler
            .compile(
                &validated,
                &mut factory,
                self.graph.registry(),
                self.graph.allocator(),
                generation,
            )
            .map_err(|_| ReuseRefusal::Compile)?;
        if !exact_zero_delay_plan(self.graph.published_plan(), &compiled.plan)
            || compiled.installs.len() != 1
            || compiled.installs[0].node != target_node
            || !compiled.removes.is_empty()
        {
            return Err(ReuseRefusal::DelayOrLatency);
        }
        Ok(TargetedPrepared {
            current: current.clone(),
            candidate: candidate.clone(),
            media_root: media_root.to_owned(),
            previous_revision,
            revision: key.project_revision,
            request_id: request.request_id,
            key,
            host_generation,
            prior,
            source_map: lowered.source_map,
            spec: lowered.spec,
            compiled,
            target: target_connection,
        })
    }

    fn verify_targeted_sources(
        &self,
        current: &Project,
        media_root: &Path,
    ) -> Result<BTreeMap<synvelis_project::SourceId, AudioFormat>, ReuseRefusal> {
        let mut formats = BTreeMap::new();
        for (binding, digest) in self.bindings.iter().zip(&self.playback_digests) {
            let source = current
                .sources
                .get(&binding.source_id)
                .ok_or(ReuseRefusal::Source)?;
            if &source.content_digest != digest {
                return Err(ReuseRefusal::Source);
            }
            let canonical =
                crate::resolver::canonical_format(current, binding.source_id, media_root)
                    .map_err(|_| ReuseRefusal::Source)?;
            if canonical != binding.canonical {
                return Err(ReuseRefusal::Source);
            }
            formats.insert(binding.source_id, canonical);
        }
        Ok(formats)
    }

    fn check_targeted_new(
        &self,
        connection: &RetainedConnection,
        prior: &PriorWitness,
        host: &Rc<RefCell<PluginHost>>,
        state: &synvelis_project::preset_state::PluginPresetStateRef,
        vended: Option<&VendedAttachment>,
    ) -> Result<(), ReuseRefusal> {
        let handle = connection.state_handle.ok_or(ReuseRefusal::ActualHost)?;
        if prior.attachments.iter().any(|a| a.handle == handle) {
            return Err(ReuseRefusal::ActualHost);
        }
        let previous = prior
            .attachments
            .iter()
            .find(|a| a.processor == connection.processor)
            .ok_or(ReuseRefusal::ActualHost)?;
        let parameters = self.checked_preset_parameters(connection, host, state, vended)?;
        if parameters.params() != previous.parameters.params() {
            return Err(ReuseRefusal::ActualHost);
        }
        Ok(())
    }

    fn checked_preset_parameters(
        &self,
        connection: &RetainedConnection,
        host: &Rc<RefCell<PluginHost>>,
        state: &synvelis_project::preset_state::PluginPresetStateRef,
        vended: Option<&VendedAttachment>,
    ) -> Result<ParameterSnapshot, ReuseRefusal> {
        let handle = connection.state_handle.ok_or(ReuseRefusal::ActualHost)?;
        let (_, status) = attached_snapshot(connection, vended)?;
        if status.physical_calls != 0 || connection.processor != state.target().processor {
            return Err(ReuseRefusal::ActualHost);
        }
        let endpoint = self
            .host
            .parameter_snapshot_endpoint(handle)
            .ok_or(ReuseRefusal::ActualHost)?;
        if !endpoint.is_report_source(&PluginReportDrain::new(Rc::clone(host)), handle) {
            return Err(ReuseRefusal::ActualHost);
        }
        let mut host = host
            .try_borrow_mut()
            .map_err(|_| ReuseRefusal::ActualHost)?;
        crate::host::verify_unplayed_preset(&mut host, handle, state)
            .map_err(|_| ReuseRefusal::ActualHost)
    }

    // Like the existing external precommit hook, the private caller
    // must not reenter the host or runtime with unrelated edits.
    #[cfg(test)]
    fn publish_targeted_preset<E>(
        &mut self,
        prepared: TargetedPrepared,
        current: &Project,
        revision: ProjectRevision,
        candidate: &Project,
        host: &Rc<RefCell<PluginHost>>,
        precommit: impl FnOnce() -> Result<(), E>,
    ) -> Result<RoutingActivationReceipt, ReusePublishError<E>> {
        self.publish_targeted_preset_with(
            prepared, current, revision, candidate, host, None, None, None, precommit,
        )
    }

    #[expect(clippy::too_many_arguments)]
    pub(crate) fn publish_targeted_preset_with<E>(
        &mut self,
        prepared: TargetedPrepared,
        current: &Project,
        revision: ProjectRevision,
        candidate: &Project,
        host: &Rc<RefCell<PluginHost>>,
        old_controls: Option<&BTreeMap<ProcessorId, VendedAttachment>>,
        new_control: Option<&VendedAttachment>,
        captured: Option<&QuiescedStateCapture>,
        precommit: impl FnOnce() -> Result<(), E>,
    ) -> Result<RoutingActivationReceipt, ReusePublishError<E>> {
        if old_controls.is_some() != captured.is_some()
            || new_control.is_some() != captured.is_some()
            || *current != prepared.current
            || *candidate != prepared.candidate
            || revision != prepared.previous_revision
            || self.host.capability_generation() != prepared.host_generation
        {
            return Err(ReusePublishError::Proof(ReuseRefusal::Boundary));
        }
        let now = self
            .prior_targeted_witness_with(
                current,
                revision,
                host,
                old_controls,
                captured.map(|capture| (prepared.target.processor, capture)),
            )
            .map_err(ReusePublishError::Proof)?;
        if now.generation != prepared.prior.generation
            || now.cursor != prepared.prior.cursor
            || now.processed != prepared.prior.processed
            || now.attachments != prepared.prior.attachments
            || !exact_zero_delay_plan(self.graph.published_plan(), &prepared.compiled.plan)
        {
            return Err(ReusePublishError::Proof(ReuseRefusal::Boundary));
        }
        self.verify_targeted_sources(current, &prepared.media_root)
            .map_err(ReusePublishError::Proof)?;
        let state = candidate
            .plugin_instances
            .instances
            .get(&prepared.target.processor)
            .and_then(|p| p.authored_state.as_ref())
            .ok_or(ReusePublishError::Proof(ReuseRefusal::Boundary))?;
        self.check_targeted_new(&prepared.target, &now, host, state, new_control)
            .map_err(ReusePublishError::Proof)?;
        let generation = prepared.compiled.plan.generation;
        let previous = now.generation;
        let target_id = prepared.target.processor;
        let old = self
            .connections
            .get_mut(&previous)
            .ok_or(ReusePublishError::Proof(ReuseRefusal::Boundary))?;
        let mut retained =
            retained_aliases(old, prepared.target).map_err(ReusePublishError::Proof)?;
        self.graph
            .publish_with_precommit(prepared.compiled, precommit)
            .map_err(|error| match error {
                PrecommitPublishError::Activation(error) => ReusePublishError::Activation(error),
                PrecommitPublishError::Precommit(error) => ReusePublishError::Precommit(error),
                _ => ReusePublishError::Proof(ReuseRefusal::Boundary),
            })?;
        // No fallible old state operation after commit. Existing
        // non-target actual resource owner is aliased until new Active,
        // its one unvended control moves to the new generation.
        for (old, next) in old.iter_mut().zip(&mut retained) {
            if old.processor != target_id {
                next.control = old.control.take();
            }
        }
        self.connections.insert(generation, retained);
        // Keep producers, decoder handles, seek/drain nonces, stats,
        // clock, cursor, terminal root and old actual lease ownership.
        self.source_map = Some(prepared.source_map);
        if let Some(map) = self.source_map.as_ref() {
            let _ = self
                .probes
                .on_publish(&self.graph, &prepared.spec, candidate, map);
        }
        self.published_spec = Some(prepared.spec);
        self.ledger.planned_generation = Some(generation);
        self.ledger.published_generation = Some(generation);
        self.ledger.published_request_id = Some(prepared.request_id);
        self.ledger.published_host_capability_generation = Some(prepared.host_generation);
        self.ledger.pending = Some(PendingActivation {
            key: prepared.key.clone(),
            request_id: prepared.request_id,
            generation,
            project_revision: prepared.revision,
            frames: 0,
            progress: super::ActivationProgress::SincePublish(now.processed),
        });
        Ok(self.record_state(
            Some(prepared.request_id),
            Some(prepared.key),
            RoutingActivationState::Published {
                project_revision: prepared.revision,
                generation,
            },
        ))
    }
}

#[cfg(test)]
#[path = "targeted_preset_tests.rs"]
mod tests;

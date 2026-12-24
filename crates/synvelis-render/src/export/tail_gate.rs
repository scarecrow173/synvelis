//! One-shot live L1 proof intake and the master render's terminal gate.
//! The receipt is acquired from the actual Activated control owner, not from
//! request metadata or an output hook. The graph and its lease stay live
//! through the final synchronous readback and the stop/revalidation boundary.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::mem;
use std::rc::Rc;
use std::time::{Duration, Instant};

use ruviform_audio_core::AudioFormat;
use ruviform_audio_plugin_bridge::{OfflineAttestationStatus, OfflineRenderAttestation};
use ruviform_graph::{EdgeDelay, NodeId, PortFormat, PortId, ValidatedGraph};
use ruviform_plugin_core::HostError;
use ruviform_plugin_host::{HostCommand, HostReply, PluginHandle, PluginHost};
use synvelis_player::host::AttestedProcessorConnection;
use synvelis_player::{
    PluginHostProcessors, ProcessorConnectError, ProcessorConnectRequest, ProcessorConnection,
    ProcessorHost,
};
use synvelis_project::{
    ContentDigest, PluginRef, ProcessorBinding, ProcessorId, RuntimeInstanceId,
};

use crate::plugin_tail::{
    L1PluginTailError, L1PluginTailProof, PluginTailBinding, PluginTailKind, require_current_at,
};

const MAX_PROOF_AGE: Duration = Duration::from_secs(60);

/// Failure to admit or revalidate declared tail for a live L1 master export.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum L1TailExportError {
    /// No eligible L1 route, incompatible capture/tail policy, or local inserts.
    UnsupportedShape,
    /// No live proof was collected for this render.
    MissingCapture,
    /// A second observation or a second consumption cannot replace the proof.
    ConflictingCapture,
    /// The proof does not belong to the exact processor, owner, artifact or attested state.
    BindingMismatch,
    /// The declared tail is unavailable or unbounded.
    NonFinite,
    /// The requested output does not cover the actual finite declaration.
    InsufficientTail,
    /// An overlapping borrow would make control ownership ambiguous.
    OwnerBusy,
    /// The control owner did not acknowledge leaving Processing.
    StopNotAcknowledged,
    /// Stop failed on the actual control owner.
    Stop(HostError),
    /// The owner refused to issue or revalidate the evidence.
    Evidence(L1PluginTailError),
}

impl fmt::Display for L1TailExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "L1 master tail verification rejected: {self:?}")
    }
}

impl std::error::Error for L1TailExportError {}

impl From<L1PluginTailError> for L1TailExportError {
    fn from(error: L1PluginTailError) -> Self {
        Self::Evidence(error)
    }
}

struct Captured {
    binding: PluginTailBinding,
    proof: L1PluginTailProof,
}

#[derive(Default)]
enum CaptureSlot {
    #[default]
    Empty,
    Ready(Box<Captured>),
    Failed(L1TailExportError),
    Consumed,
}

/// Shared intake for the offline owner's pre-Start callback and the one
/// master export it serves. Cloning the intake does not clone evidence.
/// Create a new intake for each render. It is not an IPC grant.
#[derive(Clone, Default)]
pub struct L1TailExportCapture(Rc<RefCell<CaptureSlot>>);

impl L1TailExportCapture {
    /// Collect exactly once on the same actual Activated instance that will
    /// be connected to the render. The caller supplies its owner binding,
    /// not a tail value, state receipt or approval from IPC.
    ///
    /// # Errors
    ///
    /// A duplicate capture poisons the intake; an acquisition failure stays
    /// failed. It is never valid to retry within the same intake.
    pub fn observe(
        &self,
        host: &mut PluginHost,
        binding: PluginTailBinding,
    ) -> Result<(), L1TailExportError> {
        self.record(host, Ok(binding))
    }

    fn record(
        &self,
        host: &mut PluginHost,
        binding: Result<PluginTailBinding, L1TailExportError>,
    ) -> Result<(), L1TailExportError> {
        let mut slot = self
            .0
            .try_borrow_mut()
            .map_err(|_| L1TailExportError::OwnerBusy)?;
        if !matches!(*slot, CaptureSlot::Empty) {
            *slot = CaptureSlot::Failed(L1TailExportError::ConflictingCapture);
            return Err(L1TailExportError::ConflictingCapture);
        }
        let captured = binding.and_then(|binding| {
            let proof = L1PluginTailProof::observe(host, binding.clone())?;
            Ok(Captured { binding, proof })
        });
        match captured {
            Ok(captured) => {
                *slot = CaptureSlot::Ready(Box::new(captured));
                Ok(())
            }
            Err(error) => {
                *slot = CaptureSlot::Failed(error);
                Err(error)
            }
        }
    }

    fn consume(&self) -> Result<Box<Captured>, L1TailExportError> {
        let mut slot = self
            .0
            .try_borrow_mut()
            .map_err(|_| L1TailExportError::OwnerBusy)?;
        match mem::replace(&mut *slot, CaptureSlot::Consumed) {
            CaptureSlot::Ready(value) => Ok(value),
            CaptureSlot::Failed(error) => Err(error),
            CaptureSlot::Empty => Err(L1TailExportError::MissingCapture),
            CaptureSlot::Consumed => Err(L1TailExportError::ConflictingCapture),
        }
    }
}

/// Adapter private to the guarded export. No one supplies a synthetic
/// observation, and an observer is never left installed on the owner.
pub(super) struct LiveTailHost<'a> {
    pub(super) inner: &'a mut PluginHostProcessors,
    pub(super) capture: ObservedTailCapture,
}

/// One capture per processor, private to the automatic export route.
/// Each slot retains its original one-shot/poison-on-duplicate semantics.
#[derive(Clone, Default)]
pub(super) struct ObservedTailCapture(Rc<RefCell<BTreeMap<ProcessorId, L1TailExportCapture>>>);

impl ObservedTailCapture {
    fn slot(&self, processor: ProcessorId) -> Result<L1TailExportCapture, L1TailExportError> {
        Ok(self
            .0
            .try_borrow_mut()
            .map_err(|_| L1TailExportError::OwnerBusy)?
            .entry(processor)
            .or_default()
            .clone())
    }

    fn consume(&self, processor: ProcessorId) -> Result<Box<Captured>, L1TailExportError> {
        let slots = self
            .0
            .try_borrow()
            .map_err(|_| L1TailExportError::OwnerBusy)?;
        slots
            .get(&processor)
            .ok_or(L1TailExportError::MissingCapture)?
            .consume()
    }
}

impl ProcessorHost for LiveTailHost<'_> {
    fn connect(
        &mut self,
        request: ProcessorConnectRequest,
    ) -> Result<ProcessorConnection, ProcessorConnectError> {
        self.connect_with_offline_attestation(request)
            .map(|attested| attested.connection)
    }

    fn connect_with_offline_attestation(
        &mut self,
        request: ProcessorConnectRequest,
    ) -> Result<AttestedProcessorConnection, ProcessorConnectError> {
        self.connect_with_offline_attestation_and_preset_state(request, None)
    }

    fn connect_with_offline_attestation_and_preset_state(
        &mut self,
        request: ProcessorConnectRequest,
        state: Option<&synvelis_project::preset_state::PluginPresetStateRef>,
    ) -> Result<AttestedProcessorConnection, ProcessorConnectError> {
        let capture = &self.capture;
        self.inner
            .connect_observing_offline_attestation_with_preset_state(
                &request,
                state,
                |host, handle, request, attestation| {
                    // The result is saved once, including refusal. No caller
                    // supplied generation, state digest or tail substitutes.
                    if let Ok(slot) = capture.slot(request.processor.id) {
                        let _ = slot.record(host, attested_binding(handle, request, attestation));
                    }
                },
            )
    }
}

fn attested_binding(
    handle: PluginHandle,
    request: &ProcessorConnectRequest,
    attestation: &OfflineRenderAttestation,
) -> Result<PluginTailBinding, L1TailExportError> {
    let mismatch = L1TailExportError::BindingMismatch;
    let ProcessorBinding::Resolved(plugin) = &request.processor.binding else {
        return Err(mismatch);
    };
    let scope = attestation.scope();
    if attestation.status() != OfflineAttestationStatus::Verified
        || scope.plugin_id != plugin.descriptor
        || scope.plugin_version != plugin.version
        || scope.port_format != request.port_format
    {
        return Err(mismatch);
    }
    let state_digest = format!("sha256:{}", scope.initial_state_sha256)
        .parse::<ContentDigest>()
        .map_err(|_| mismatch)?;
    Ok(PluginTailBinding {
        runtime: super::OFFLINE_EXPORT_RUNTIME,
        binding_generation: request.generation,
        processor: request.processor.id,
        handle,
        plugin: plugin.clone(),
        artifact: scope.artifact.clone(),
        abi: scope.abi,
        host_mode: scope.host_mode,
        state_digest,
        format: request.port_format,
    })
}

enum CaptureSource {
    Manual(L1TailExportCapture),
    Observed(ObservedTailCapture),
}

impl CaptureSource {
    fn required_tail(
        &self,
        graph: &ValidatedGraph,
        output: PortId,
        local: &BTreeMap<NodeId, u64>,
    ) -> Result<u64, L1TailExportError> {
        let audible = output_tail_bound(graph, output, local)?;
        match self {
            // The explicit single-capture contract also covers its processor
            // when disconnected; it is never a substitute for the output proof.
            Self::Manual(_) => local
                .values()
                .next()
                .map(|&frames| audible.max(frames))
                .ok_or(L1TailExportError::MissingCapture),
            Self::Observed(_) => Ok(audible),
        }
    }
}

#[derive(Clone, Copy)]
enum TailGateMode {
    Strict,
    ExplicitLimit,
}

pub(super) struct TailGate {
    capture: CaptureSource,
    host: Rc<RefCell<PluginHost>>,
    mode: TailGateMode,
}

pub(super) struct ConnectedL1<'a> {
    pub(super) runtime: RuntimeInstanceId,
    pub(super) generation: u64,
    pub(super) processor: ProcessorId,
    pub(super) handle: PluginHandle,
    pub(super) plugin: &'a PluginRef,
    pub(super) format: AudioFormat,
    pub(super) attestation: &'a OfflineRenderAttestation,
}

pub(super) struct ArmedTail {
    host: Rc<RefCell<PluginHost>>,
    captured: Vec<Captured>,
    mode: TailGateMode,
}

impl TailGate {
    pub(super) fn manual(capture: L1TailExportCapture, host: Rc<RefCell<PluginHost>>) -> Self {
        Self {
            capture: CaptureSource::Manual(capture),
            host,
            mode: TailGateMode::Strict,
        }
    }

    pub(super) fn observed(capture: ObservedTailCapture, host: Rc<RefCell<PluginHost>>) -> Self {
        Self {
            capture: CaptureSource::Observed(capture),
            host,
            mode: TailGateMode::Strict,
        }
    }

    pub(super) fn observed_limit(
        capture: ObservedTailCapture,
        host: Rc<RefCell<PluginHost>>,
    ) -> Self {
        Self {
            capture: CaptureSource::Observed(capture),
            host,
            mode: TailGateMode::ExplicitLimit,
        }
    }

    pub(super) fn accepts_request(&self, requested: Option<crate::TailPolicy>) -> bool {
        matches!(
            (self.mode, requested),
            (TailGateMode::Strict, Some(crate::TailPolicy::Known(_)))
                | (
                    TailGateMode::ExplicitLimit,
                    Some(crate::TailPolicy::Estimated(_))
                )
        )
    }

    pub(super) fn admit(
        &self,
        connections: &[(NodeId, ConnectedL1<'_>)],
        graph: &ValidatedGraph,
        output: PortId,
        requested_tail: u64,
    ) -> Result<ArmedTail, L1TailExportError> {
        if connections.is_empty()
            || matches!(self.capture, CaptureSource::Manual(_)) && connections.len() != 1
        {
            return Err(L1TailExportError::UnsupportedShape);
        }
        let mut host = self
            .host
            .try_borrow_mut()
            .map_err(|_| L1TailExportError::OwnerBusy)?;
        let mut owners = Vec::with_capacity(connections.len());
        let mut local = BTreeMap::new();
        let mut seen_nodes = BTreeSet::new();
        for (node, connected) in connections {
            let captured = match &self.capture {
                CaptureSource::Manual(manual) => manual.consume()?,
                CaptureSource::Observed(observed) => observed.consume(connected.processor)?,
            };
            let kind = check_capture(&mut host, &captured, connected)?;
            if !seen_nodes.insert(*node) {
                return Err(L1TailExportError::ConflictingCapture);
            }
            match (self.mode, kind) {
                (_, PluginTailKind::Finite(frames)) => {
                    local.insert(*node, frames);
                }
                (TailGateMode::Strict, _) => return Err(L1TailExportError::NonFinite),
                // Leave nonfinite declarations OUT of the known-part
                // arithmetic. This traversal only checks the supported
                // graph shape and overflow for an explicit limit; its
                // numerical result cannot authorize Estimated output.
                (TailGateMode::ExplicitLimit, _) => {}
            }
            owners.push(*captured);
        }
        let bound = self.capture.required_tail(graph, output, &local)?;
        if matches!(self.mode, TailGateMode::Strict) && requested_tail < bound {
            return Err(L1TailExportError::InsufficientTail);
        }
        Ok(ArmedTail {
            host: Rc::clone(&self.host),
            captured: owners,
            mode: self.mode,
        })
    }
}

fn check_capture(
    host: &mut PluginHost,
    captured: &Captured,
    connected: &ConnectedL1<'_>,
) -> Result<PluginTailKind, L1TailExportError> {
    let binding = &captured.binding;
    let scope = connected.attestation.scope();
    let assumed_state = binding.state_digest.to_string();
    if binding.runtime != connected.runtime
        || binding.binding_generation != connected.generation
        || binding.processor != connected.processor
        || binding.handle != connected.handle
        || &binding.plugin != connected.plugin
        || binding.format != connected.format
        || binding.artifact != scope.artifact
        || binding.abi != scope.abi
        || binding.host_mode != scope.host_mode
        || assumed_state.strip_prefix("sha256:") != Some(scope.initial_state_sha256.as_str())
    {
        return Err(L1TailExportError::BindingMismatch);
    }
    captured.proof.require_same_owner(host, binding.handle)?;
    Ok(captured.proof.observed_kind())
}

/// Longest additive path to the actual audio output. This is independent of
/// processor/compensation latency; a branch outside the output ancestry
/// cannot lengthen the published audible duration.
fn output_tail_bound(
    graph: &ValidatedGraph,
    output: PortId,
    local: &BTreeMap<NodeId, u64>,
) -> Result<u64, L1TailExportError> {
    let spec = graph.spec();
    let output = spec
        .port(output)
        .ok_or(L1TailExportError::UnsupportedShape)?
        .owner();
    let mut parents = BTreeMap::<NodeId, Vec<(NodeId, EdgeDelay)>>::new();
    for edge in spec.connections() {
        let port = spec
            .port(edge.to().port)
            .ok_or(L1TailExportError::UnsupportedShape)?;
        if matches!(port.format(), PortFormat::Audio(_)) {
            parents
                .entry(port.owner())
                .or_default()
                .push((edge.from().node, edge.delay()));
        }
    }

    // Walk backwards so disconnected branches also cannot overflow this bound.
    let mut ancestors = std::collections::BTreeSet::new();
    let mut work = vec![output];
    while let Some(node) = work.pop() {
        if ancestors.insert(node) {
            for &(parent, delay) in parents.get(&node).into_iter().flatten() {
                // Only delays that feed this output affect its tail proof.
                // Never treat an audible declared delay as zero.
                if delay != EdgeDelay::Zero {
                    return Err(L1TailExportError::UnsupportedShape);
                }
                work.push(parent);
            }
        }
    }

    let mut bounds = BTreeMap::new();
    for &node in graph.mapping().node_order() {
        if !ancestors.contains(&node) {
            continue;
        }
        let mut upstream = 0_u64;
        for (parent, _) in parents.get(&node).into_iter().flatten() {
            upstream = upstream.max(
                *bounds
                    .get(parent)
                    .ok_or(L1TailExportError::UnsupportedShape)?,
            );
        }
        bounds.insert(
            node,
            upstream
                .checked_add(local.get(&node).copied().unwrap_or(0))
                .ok_or(L1TailExportError::InsufficientTail)?,
        );
    }
    bounds
        .get(&output)
        .copied()
        .ok_or(L1TailExportError::UnsupportedShape)
}

impl ArmedTail {
    pub(super) fn verify(self) -> Result<(), L1TailExportError> {
        let mut host = self
            .host
            .try_borrow_mut()
            .map_err(|_| L1TailExportError::OwnerBusy)?;
        let verified = self.captured.into_iter().map(|captured| {
            let binding = &captured.binding;
            captured
                .proof
                .require_same_owner(&mut host, binding.handle)?;
            let reply = host
                .execute(HostCommand::StopProcessing {
                    handle: binding.handle,
                })
                .map_err(L1TailExportError::Stop)?;
            if !matches!(reply, HostReply::Ok) {
                return Err(L1TailExportError::StopNotAcknowledged);
            }
            match self.mode {
                TailGateMode::Strict => {
                    captured
                        .proof
                        .require_finite(&mut host, binding, MAX_PROOF_AGE)?;
                }
                TailGateMode::ExplicitLimit => {
                    captured
                        .proof
                        .require_current_for_limit(&mut host, binding, MAX_PROOF_AGE)?;
                }
            }
            Ok(captured.proof.observed_at())
        });
        verify_joint_freshness(verified, Instant::now)
    }
}

// Each item runs the owner's synchronous stop and control revalidation. All
// observations use the same validity window; the oldest must still be fresh
// after the last reply, not just at the end of its own check.
fn verify_joint_freshness(
    verified: impl Iterator<Item = Result<Instant, L1TailExportError>>,
    now: impl FnOnce() -> Instant,
) -> Result<(), L1TailExportError> {
    let mut oldest = None;
    for observed_at in verified {
        let at = observed_at?;
        oldest = Some(oldest.map_or(at, |previous: Instant| previous.min(at)));
    }
    let oldest = oldest.ok_or(L1TailExportError::MissingCapture)?;
    require_current_at(oldest, now(), MAX_PROOF_AGE).map_err(L1PluginTailError::from)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use ruviform_audio_core::{ChannelLayout, SampleFormat, SampleRate};
    use ruviform_graph::{
        Activation, Availability, ConnDef, Direction, GraphBuilder, GraphProject, Multiplicity,
        NodeDef, NodeKind, PortDef, PortRef, PortRole,
    };

    use super::*;

    #[test]
    fn earlier_tail_evidence_must_still_be_fresh_after_the_last_owner_reply() {
        use std::cell::Cell;

        let start = Instant::now();
        let deadline = start + MAX_PROOF_AGE;
        let just_before = deadline.checked_sub(Duration::from_nanos(1)).unwrap();
        let newer = start + Duration::from_secs(40);
        for (last_reply, expected) in [
            (just_before, Ok(())),
            (
                deadline,
                Err(L1TailExportError::Evidence(L1PluginTailError::Tail(
                    crate::plugin_tail::PluginTailError::Expired,
                ))),
            ),
        ] {
            for observations in [[start, newer, newer], [newer, start, newer]] {
                let clock = Cell::new(start);
                let [first, middle, last] = observations;
                // All three individual checks pass before their own deadline.
                // The oldest observation is not necessarily the first owner.
                let checked = [
                    (first, just_before),
                    (middle, just_before),
                    (last, last_reply),
                ]
                .into_iter()
                .map(|(at, reply)| {
                    clock.set(reply);
                    assert_eq!(require_current_at(at, reply, MAX_PROOF_AGE), Ok(()));
                    Ok(at)
                });
                assert_eq!(verify_joint_freshness(checked, || clock.get()), expected);
                assert_eq!(clock.get(), last_reply);
            }
        }
    }

    fn processor(builder: &mut GraphBuilder) -> (PortRef, PortRef) {
        let format = PortFormat::Audio(AudioFormat {
            sample_rate: SampleRate::new(48_000).unwrap(),
            layout: ChannelLayout::Stereo,
            sample_format: SampleFormat::F32,
        });
        let port = |direction| PortDef {
            direction,
            role: PortRole::Main,
            format,
            multiplicity: Multiplicity::unbounded(0),
            capabilities: Vec::new(),
            availability: Availability::Always,
            activation: Activation::Enabled,
        };
        let (node, ports) = builder.add_node(&NodeDef {
            kind: NodeKind::Processor,
            ports: vec![port(Direction::Input), port(Direction::Output)],
        });
        (
            PortRef {
                node,
                port: ports[0],
            },
            PortRef {
                node,
                port: ports[1],
            },
        )
    }

    #[test]
    fn audible_tail_adds_serial_nodes_takes_parallel_max_and_ignores_disconnected_paths() {
        let mut b = GraphBuilder::new();
        let (sink, _) = processor(&mut b);
        // Deliberately create the downstream node before either branch, not in
        // traversal order. All paths join the same actual output port.
        let (second_in, second_out) = processor(&mut b);
        let (first_in, first_out) = processor(&mut b);
        let (parallel_in, parallel_out) = processor(&mut b);
        let (unrelated_in, unrelated_out) = processor(&mut b);
        let (separate_sink, _) = processor(&mut b);
        for (from, to) in [
            (first_out, second_in),
            (second_out, sink),
            (parallel_out, sink),
            (unrelated_out, separate_sink),
        ] {
            b.connect(&ConnDef {
                from,
                to,
                delay: EdgeDelay::Zero,
                channel_map: None,
            });
        }
        let mut graph = GraphProject::new();
        graph.prepare(b.build()).unwrap();
        let graph = graph.published().unwrap().graph();
        let mut local = BTreeMap::from([
            (first_in.node, 2),
            (second_in.node, 3),
            (parallel_in.node, 4),
            (unrelated_in.node, u64::MAX),
            (separate_sink.node, 1), // overflows only the unrelated route
        ]);
        assert_eq!(output_tail_bound(graph, sink.port, &local), Ok(5));
        local.insert(parallel_in.node, 6);
        assert_eq!(output_tail_bound(graph, sink.port, &local), Ok(6));
        local.insert(first_in.node, u64::MAX);
        assert_eq!(
            output_tail_bound(graph, sink.port, &local),
            Err(L1TailExportError::InsufficientTail)
        );
    }

    #[test]
    fn delayed_audio_is_rejected_only_when_it_feeds_the_selected_output() {
        let mut builder = GraphBuilder::new();
        let (source, signal) = processor(&mut builder);
        let (direct, _) = processor(&mut builder);
        let (delayed, delayed_out) = processor(&mut builder);
        let (downstream, _) = processor(&mut builder);
        for (from, to, delay) in [
            (signal, direct, EdgeDelay::Zero),
            (signal, delayed, EdgeDelay::Declared),
            (delayed_out, downstream, EdgeDelay::Zero),
        ] {
            builder.connect(&ConnDef {
                from,
                to,
                delay,
                channel_map: None,
            });
        }
        let mut project = GraphProject::new();
        project.prepare(builder.build()).unwrap();
        let graph = project.published().unwrap().graph();
        let local = BTreeMap::from([(source.node, 5), (direct.node, 2)]);
        assert_eq!(output_tail_bound(graph, direct.port, &local), Ok(7));
        for output in [delayed, downstream] {
            assert_eq!(
                output_tail_bound(graph, output.port, &local),
                Err(L1TailExportError::UnsupportedShape),
            );
        }
    }

    #[test]
    fn manual_tail_keeps_its_single_capture_floor_but_cannot_bypass_output_delay() {
        let mut builder = GraphBuilder::new();
        let (source, signal) = processor(&mut builder);
        let (direct, _) = processor(&mut builder);
        let (delayed, _) = processor(&mut builder);
        let (unrelated, _) = processor(&mut builder);
        for (to, delay) in [(direct, EdgeDelay::Zero), (delayed, EdgeDelay::Declared)] {
            builder.connect(&ConnDef {
                from: signal,
                to,
                delay,
                channel_map: None,
            });
        }
        let mut project = GraphProject::new();
        project.prepare(builder.build()).unwrap();
        let graph = project.published().unwrap().graph();
        let local = BTreeMap::from([(source.node, 5)]);
        let manual = CaptureSource::Manual(L1TailExportCapture::default());
        let observed = CaptureSource::Observed(ObservedTailCapture::default());
        for intake in [&manual, &observed] {
            assert_eq!(intake.required_tail(graph, direct.port, &local), Ok(5));
            assert_eq!(
                intake.required_tail(graph, delayed.port, &local),
                Err(L1TailExportError::UnsupportedShape)
            );
        }
        assert_eq!(manual.required_tail(graph, unrelated.port, &local), Ok(5));
        assert_eq!(observed.required_tail(graph, unrelated.port, &local), Ok(0));
    }

    #[test]
    fn automatic_intake_keeps_processor_slots_distinct_and_missing_is_not_zero() {
        let intake = ObservedTailCapture::default();
        let first = ProcessorId::new(1);
        let second = ProcessorId::new(2);
        let slot = intake.slot(first).unwrap();
        let mut host = PluginHost::new();
        assert_eq!(
            slot.record(&mut host, Err(L1TailExportError::BindingMismatch)),
            Err(L1TailExportError::BindingMismatch)
        );
        assert!(matches!(
            intake.consume(second),
            Err(L1TailExportError::MissingCapture)
        ));
        assert!(matches!(
            intake.consume(first),
            Err(L1TailExportError::BindingMismatch)
        ));
        assert!(matches!(
            intake.consume(first),
            Err(L1TailExportError::ConflictingCapture)
        ));
    }
}

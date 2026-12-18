//! One-shot live L1 proof intake and the master render's terminal gate.
//! The receipt is acquired from the actual Activated control owner, not from
//! request metadata or an output hook. The graph and its lease stay live
//! through the final synchronous readback and the stop/revalidation boundary.

use std::cell::RefCell;
use std::fmt;
use std::mem;
use std::rc::Rc;
use std::time::Duration;

use ruviform_audio_core::AudioFormat;
use ruviform_audio_plugin_bridge::{OfflineAttestationStatus, OfflineRenderAttestation};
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

use crate::plugin_tail::{L1PluginTailError, L1PluginTailProof, PluginTailBinding, PluginTailKind};

const MAX_PROOF_AGE: Duration = Duration::from_secs(60);

/// Failure to admit or revalidate declared tail for a live L1 master export.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum L1TailExportError {
    /// This entry requires one connected L1 processor, no local inserts, and a Known tail.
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
    pub(super) capture: L1TailExportCapture,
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
        let capture = &self.capture;
        self.inner.connect_observing_offline_attestation(
            &request,
            |host, handle, request, attestation| {
                // The result is saved once, including refusal. No caller
                // supplied generation, state digest or tail substitutes.
                let _ = capture.record(host, attested_binding(handle, request, attestation));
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

pub(super) struct TailGate {
    pub(super) capture: L1TailExportCapture,
    pub(super) host: Rc<RefCell<PluginHost>>,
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
    captured: Box<Captured>,
}

impl TailGate {
    pub(super) fn admit(
        &self,
        connected: &ConnectedL1<'_>,
        requested_tail: u64,
    ) -> Result<ArmedTail, L1TailExportError> {
        let captured = self.capture.consume()?;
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
        let mut host = self
            .host
            .try_borrow_mut()
            .map_err(|_| L1TailExportError::OwnerBusy)?;
        captured
            .proof
            .require_same_owner(&mut host, binding.handle)?;
        let PluginTailKind::Finite(frames) = captured.proof.observed_kind() else {
            return Err(L1TailExportError::NonFinite);
        };
        if requested_tail < frames {
            return Err(L1TailExportError::InsufficientTail);
        }
        Ok(ArmedTail {
            host: Rc::clone(&self.host),
            captured,
        })
    }
}

impl ArmedTail {
    pub(super) fn verify(self) -> Result<(), L1TailExportError> {
        let mut host = self
            .host
            .try_borrow_mut()
            .map_err(|_| L1TailExportError::OwnerBusy)?;
        let binding = &self.captured.binding;
        self.captured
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
        self.captured
            .proof
            .require_finite(&mut host, binding, MAX_PROOF_AGE)?;
        Ok(())
    }
}

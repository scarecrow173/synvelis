//! Live, quiescent L1 tail evidence. This adapter does not publish output or
//! authorize a cache hit, and belongs to the render owner, not an IPC caller.

use std::fmt;
use std::time::{Duration, Instant};

use ruviform_audio_plugin_bridge::{OfflineHostMode, OfflinePluginAbi, OfflinePluginArtifact};
use ruviform_plugin_core::{
    DeclaredTail, HostError, LifecycleState, PluginArtifactIdentity, PluginHostMode,
    PluginProvenance, ProvenanceAuthority, ProvenanceField, StateCaptureMode,
    StateCaptureProvenance, TailFact,
};
use ruviform_plugin_host::{HostCommand, HostReply, L1TailObservation, PluginHost};
use synvelis_project::ContentDigest;

use super::{
    FinitePluginTail, PluginTailBinding, PluginTailError, PluginTailKind, PluginTailProof,
};

/// Refusal to issue or revalidate live L1 tail evidence.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum L1PluginTailError {
    /// The live instance is not at the quiescent Activated boundary.
    NotQuiescent,
    /// The route, binary, ABI, descriptor or instance does not match.
    BindingMismatch,
    /// The required state agreement was not verified.
    UnverifiedStateCapture,
    /// Captured state bytes do not match the binding's digest.
    StateMismatch,
    /// Host refusal, including unsupported operations or transport failures.
    Host(HostError),
    /// The declaration is unavailable, non-finite, changed or expired.
    Tail(PluginTailError),
}

impl fmt::Display for L1PluginTailError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "L1 plugin tail evidence rejected: {self:?}")
    }
}

impl std::error::Error for L1PluginTailError {}

impl From<HostError> for L1PluginTailError {
    fn from(error: HostError) -> Self {
        Self::Host(error)
    }
}

impl From<PluginTailError> for L1PluginTailError {
    fn from(error: PluginTailError) -> Self {
        Self::Tail(error)
    }
}

/// One live RF observation plus the product owner's exact binding and state.
pub struct L1PluginTailProof {
    proof: PluginTailProof,
    observation: L1TailObservation,
    provenance: PluginProvenance,
}

impl L1PluginTailProof {
    /// Read state and declared tail after Activate, before Start or after Stop.
    ///
    /// Non-RT only. The caller supplies its authoritative runtime, processor,
    /// binding generation and format, not metadata from IPC. The adapter also
    /// verifies the actual ABI, binary, instance and SHA of agreed state bytes.
    ///
    /// # Errors
    ///
    /// Refuses an unusable declaration, non-quiescent owner, mismatched
    /// provenance or unverified state.
    pub fn observe(
        host: &mut PluginHost,
        binding: PluginTailBinding,
    ) -> Result<Self, L1PluginTailError> {
        let observed_at = Instant::now();
        let provenance = check_binding(host, &binding)?;
        let observation = host.observe_l1_tail(binding.handle)?;
        let proof = PluginTailProof::observe(binding, observation.declaration(), observed_at)?;
        Ok(Self {
            proof,
            observation,
            provenance,
        })
    }

    /// Revalidate the same quiescent L1 instance before using its finite bound.
    ///
    /// The RF observation is opaque; equal values on another instance or
    /// after restore cannot stand in for a fresh declaration on this owner.
    ///
    /// # Errors
    ///
    /// Refuses mismatched, expired, non-finite or stale evidence, including
    /// transport or owner failure during the recheck.
    pub fn require_finite(
        &self,
        host: &mut PluginHost,
        live: &PluginTailBinding,
        max_age: Duration,
    ) -> Result<FinitePluginTail, L1PluginTailError> {
        self.require_fresh_finite(live, max_age)?;
        if check_binding(host, live)? != self.provenance {
            return Err(L1PluginTailError::BindingMismatch);
        }
        if !host.revalidate_l1_tail(live.handle, &self.observation)? {
            return Err(PluginTailError::DeclarationStale.into());
        }
        // Waiting for the control reply may itself cross the deadline.
        self.require_fresh_finite(live, max_age)
    }

    /// Recheck the same owner/state for a deliberately estimated output.
    /// This returns no finite bound or exact-cache authority. The SDK
    /// deliberately cannot corroborate an unavailable extension; compare
    /// a freshly queried explicit Unavailable snapshot instead, and never
    /// claim that the plugin's unobservable tail length stayed constant.
    pub(crate) fn require_current_for_limit(
        &self,
        host: &mut PluginHost,
        live: &PluginTailBinding,
        max_age: Duration,
    ) -> Result<(), L1PluginTailError> {
        self.proof.require_current_kind(
            live,
            self.observation.declaration(),
            Instant::now(),
            max_age,
        )?;
        if check_binding(host, live)? != self.provenance {
            return Err(L1PluginTailError::BindingMismatch);
        }
        let current = match self.observation.declaration() {
            DeclaredTail::Snapshot(snapshot) if snapshot.fact == TailFact::Unavailable => {
                host.observe_l1_tail(live.handle)?.declaration()
            }
            _ => {
                if !host.revalidate_l1_tail(live.handle, &self.observation)? {
                    return Err(PluginTailError::DeclarationStale.into());
                }
                self.observation.declaration()
            }
        };
        // Check freshness after waiting on the actual control reply.
        self.proof
            .require_current_kind(live, current, Instant::now(), max_age)?;
        Ok(())
    }

    pub(crate) const fn observed_at(&self) -> Instant {
        self.proof.observed_at
    }

    pub(crate) fn observed_kind(&self) -> PluginTailKind {
        self.proof.observed_kind()
    }

    // Metadata only: unlike the tail query, provenance is available while
    // processing. Authenticate the handle before a terminal stop can touch it.
    pub(crate) fn require_same_owner(
        &self,
        host: &mut PluginHost,
        handle: ruviform_plugin_core::PluginHandle,
    ) -> Result<(), L1PluginTailError> {
        match host.execute(HostCommand::QueryProvenance { handle })? {
            HostReply::Provenance { provenance } if *provenance == self.provenance => Ok(()),
            _ => Err(L1PluginTailError::BindingMismatch),
        }
    }

    fn require_fresh_finite(
        &self,
        live: &PluginTailBinding,
        max_age: Duration,
    ) -> Result<FinitePluginTail, L1PluginTailError> {
        self.proof
            .require_finite(
                live,
                self.observation.declaration(),
                Instant::now(),
                max_age,
            )
            .map_err(Into::into)
    }
}

fn observed<T>(field: &ProvenanceField<T>) -> Option<&T> {
    match field {
        ProvenanceField::Value {
            value,
            authority: ProvenanceAuthority::HostObserved,
        } => Some(value),
        _ => None,
    }
}

fn check_binding(
    host: &mut PluginHost,
    binding: &PluginTailBinding,
) -> Result<PluginProvenance, L1PluginTailError> {
    let OfflinePluginArtifact::BinarySha256(artifact) = &binding.artifact else {
        return Err(L1PluginTailError::BindingMismatch);
    };
    let abi = match binding.abi {
        OfflinePluginAbi::Clap => "clap",
        OfflinePluginAbi::Vst3 => "vst3",
        _ => return Err(L1PluginTailError::BindingMismatch),
    };
    let handle = binding.handle;
    if binding.host_mode != OfflineHostMode::L1 {
        return Err(L1PluginTailError::BindingMismatch);
    }
    if host.lifecycle_state(handle) != Some(LifecycleState::Activated) {
        return Err(L1PluginTailError::NotQuiescent);
    }
    let HostReply::Provenance { provenance } =
        host.execute(HostCommand::QueryProvenance { handle })?
    else {
        return Err(L1PluginTailError::BindingMismatch);
    };
    if observed(&provenance.host_mode) != Some(&PluginHostMode::OutOfProcess)
        || observed(&provenance.abi).map(String::as_str) != Some(abi)
        || !matches!(
            observed(&provenance.artifact),
            Some(PluginArtifactIdentity::BinarySha256(sha)) if sha == artifact
        )
        || !matches!(
            &provenance.descriptor,
            ProvenanceField::Value { value, authority: ProvenanceAuthority::ScanVerified }
                if value.id == binding.plugin.descriptor && value.version == binding.plugin.version
        )
        || observed(&provenance.instance).is_none()
        || observed(&provenance.adapter_revision).is_none_or(String::is_empty)
    {
        return Err(L1PluginTailError::BindingMismatch);
    }
    check_agreed_state(host, binding)?;
    Ok(*provenance)
}

fn check_agreed_state(
    host: &mut PluginHost,
    binding: &PluginTailBinding,
) -> Result<(), L1PluginTailError> {
    let handle = binding.handle;
    let HostReply::StateCaptureAgreement { context } =
        host.execute(HostCommand::BeginStateCapture { handle })?
    else {
        return Err(L1PluginTailError::UnverifiedStateCapture);
    };
    if context.boundary() != LifecycleState::Activated {
        return Err(L1PluginTailError::UnverifiedStateCapture);
    }
    let token = context.token();
    let HostReply::CapturedState { outcome } = host.execute(HostCommand::CaptureState {
        handle,
        mode: StateCaptureMode::Agreed { token },
    })?
    else {
        return Err(L1PluginTailError::UnverifiedStateCapture);
    };
    if !matches!(
        outcome.provenance,
        StateCaptureProvenance::VerifiedAgreement {
            token: echoed, lifecycle: LifecycleState::Activated
        } if echoed == token
    ) {
        return Err(L1PluginTailError::UnverifiedStateCapture);
    }
    if ContentDigest::sha256(&outcome.bytes) != binding.state_digest {
        return Err(L1PluginTailError::StateMismatch);
    }
    Ok(())
}

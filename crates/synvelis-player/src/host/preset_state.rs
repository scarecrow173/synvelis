//! Exact revision-owned opaque state attachment for a new Dedicated L1
//! instance. No lifecycle verb ever targets the outgoing instance.

use ruviform_plugin_core::{
    LifecycleState, ParameterEnumerationStatus, ParameterSnapshot, PluginArtifactIdentity,
    PluginProvenance, ProvenanceAuthority, ProvenanceField,
};
use ruviform_plugin_host::{
    HostCommand, HostError, HostReply, PluginHandle, PluginHost, ReportDrain, RunnerSharing,
};
use ruviform_plugin_vst3::preset::{PresetClassId, PresetLayout, decode_v1, encode_v1};
use synvelis_project::{
    plugin_state::PluginStateStore,
    preset_state::{PluginPresetStateRef, Vst3PresetStateLayout},
};

use super::{ProcessorConnectError, ProcessorConnectRequest};

/// Authored preset state attach refusal; no state or audio fallback may
/// be minted as a successful connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PresetStateConnectError {
    /// This host does not implement authored preset state connections.
    UnsupportedRoute,
    /// No trusted read-only CAS resolver belongs to this host.
    StoreUnavailable,
    /// The opaque content address is not available and byte-verified.
    BlobUnverified,
    /// Reference ownership, actual artifact/class/ABI or instance changed.
    BindingMismatch,
    /// The registered route cannot mint a dedicated candidate.
    Isolation(HostError),
    /// Opaque VST3 component/controller framing does not roundtrip.
    FramingMismatch,
    /// A candidate-side control operation refused.
    Host(HostError),
    /// The candidate has no authoritative current parameter catalog.
    ParametersUnavailable,
    /// The opaque state changed its attach-time parameter contract.
    ParametersChanged,
    /// The candidate did not produce byte-exact restored state at the
    /// Activated, non-processing boundary.
    ReadbackMismatch,
}

impl From<PresetStateConnectError> for ProcessorConnectError {
    fn from(error: PresetStateConnectError) -> Self {
        Self::PresetState(error)
    }
}

pub(crate) struct RestoredPreset {
    pub(crate) reference: PluginPresetStateRef,
    pub(crate) provenance: PluginProvenance,
    pub(crate) parameters: ParameterSnapshot,
}

pub(super) struct PreparedStateAttach {
    reference: PluginPresetStateRef,
    bytes: Vec<u8>,
}

impl PreparedStateAttach {
    // Before instantiate: reject foreign metadata, unavailable CAS and
    // malformed state bytes without invoking any plugin hook.
    pub(super) fn read(
        request: &ProcessorConnectRequest,
        state: &PluginPresetStateRef,
        store: Option<&dyn PluginStateStore>,
    ) -> Result<Self, PresetStateConnectError> {
        use synvelis_project::ProcessorBinding;
        let target = state.target();
        if request.processor.id != target.processor
            || !matches!(&request.processor.binding, ProcessorBinding::Resolved(plugin) if plugin == &target.plugin)
            || PresetClassId::from_native_descriptor_id(&target.plugin.descriptor)
                != Some(PresetClassId(target.class_id))
        {
            return Err(PresetStateConnectError::BindingMismatch);
        }
        let bytes = state
            .read_verified(store.ok_or(PresetStateConnectError::StoreUnavailable)?)
            .map_err(|_| PresetStateConnectError::BlobUnverified)?;
        let layout = match target.layout {
            Vst3PresetStateLayout::Single => PresetLayout::Single,
            Vst3PresetStateLayout::Distributed => PresetLayout::Distributed,
        };
        let class = PresetClassId(target.class_id);
        let framed = encode_v1(&bytes, class, layout)
            .map_err(|_| PresetStateConnectError::FramingMismatch)?;
        if decode_v1(&framed, class, layout)
            .map_err(|_| PresetStateConnectError::FramingMismatch)?
            != bytes
        {
            return Err(PresetStateConnectError::FramingMismatch);
        }
        Ok(Self {
            reference: state.clone(),
            bytes,
        })
    }

    pub(super) fn restore(
        self,
        host: &mut PluginHost,
        handle: PluginHandle,
    ) -> Result<RestoredPreset, PresetStateConnectError> {
        let before = provenance(host, handle, &self.reference, LifecycleState::Activated)?;
        let parameters = current_parameters(host, handle)?;
        expect_ok(
            host,
            HostCommand::RestoreState {
                handle,
                bytes: self.bytes.clone(),
            },
        )?;
        let restored = current_parameters(host, handle)?;
        if restored.params() != parameters.params() {
            return Err(PresetStateConnectError::ParametersChanged);
        }
        let HostReply::State { bytes } = host
            .execute(HostCommand::SaveState { handle })
            .map_err(PresetStateConnectError::Host)?
        else {
            return Err(PresetStateConnectError::ReadbackMismatch);
        };
        if bytes != self.bytes
            || provenance(host, handle, &self.reference, LifecycleState::Activated)? != before
        {
            return Err(PresetStateConnectError::ReadbackMismatch);
        }
        Ok(RestoredPreset {
            reference: self.reference,
            provenance: before,
            parameters: restored,
        })
    }
}

// A pre-start restore does not certify the instance after StartProcessing.
// The caller proves zero physical calls and the exact attachment first.
pub(crate) fn verify_unplayed_preset(
    host: &mut PluginHost,
    handle: PluginHandle,
    reference: &PluginPresetStateRef,
) -> Result<ParameterSnapshot, PresetStateConnectError> {
    if host.runner_sharing(handle) != Ok(RunnerSharing::Dedicated) {
        return Err(PresetStateConnectError::BindingMismatch);
    }
    provenance(host, handle, reference, LifecycleState::Processing)?;
    let HostReply::State { bytes } = host
        .execute(HostCommand::SaveState { handle })
        .map_err(PresetStateConnectError::Host)?
    else {
        return Err(PresetStateConnectError::ReadbackMismatch);
    };
    if bytes.len() as u64 != reference.byte_len()
        || synvelis_project::ContentDigest::sha256(&bytes) != reference.digest()
    {
        return Err(PresetStateConnectError::ReadbackMismatch);
    }
    // A late notice cannot be discarded and the earlier bindings reused.
    let mut notices = Vec::new();
    if host
        .drain_param_notices(handle, &mut notices)
        .map_err(PresetStateConnectError::Host)?
        != ReportDrain::Drained
        || !notices.is_empty()
    {
        return Err(PresetStateConnectError::ParametersChanged);
    }
    match host
        .execute(HostCommand::GetParameterSnapshot { handle })
        .map_err(PresetStateConnectError::Host)?
    {
        HostReply::ParameterSnapshot {
            status: ParameterEnumerationStatus::Current(current),
        } => Ok(current),
        _ => Err(PresetStateConnectError::ParametersUnavailable),
    }
}

fn provenance(
    host: &mut PluginHost,
    handle: PluginHandle,
    reference: &PluginPresetStateRef,
    lifecycle: LifecycleState,
) -> Result<PluginProvenance, PresetStateConnectError> {
    if host.lifecycle_state(handle) != Some(lifecycle) {
        return Err(PresetStateConnectError::BindingMismatch);
    }
    let HostReply::Provenance { provenance } = host
        .execute(HostCommand::QueryProvenance { handle })
        .map_err(PresetStateConnectError::Host)?
    else {
        return Err(PresetStateConnectError::BindingMismatch);
    };
    let target = reference.target();
    let raw_digest = target.artifact_digest.to_string();
    let raw_digest = raw_digest
        .strip_prefix("sha256:")
        .ok_or(PresetStateConnectError::BindingMismatch)?;
    if !matches!(&provenance.artifact, ProvenanceField::Value {
            value: PluginArtifactIdentity::BinarySha256(actual),
            authority: ProvenanceAuthority::HostObserved,
        } if actual == raw_digest)
        || !matches!(
            &provenance.host_mode,
            ProvenanceField::Value {
                value: ruviform_plugin_core::PluginHostMode::OutOfProcess,
                authority: ProvenanceAuthority::HostObserved,
            }
        )
        || !matches!(&provenance.abi, ProvenanceField::Value {
                value: abi, authority: ProvenanceAuthority::HostObserved,
            } if abi == "vst3")
        || !matches!(&provenance.descriptor, ProvenanceField::Value {
                value: descriptor, authority: ProvenanceAuthority::ScanVerified,
            } if descriptor.id == target.plugin.descriptor && descriptor.version == target.plugin.version)
        || !matches!(&provenance.instance, ProvenanceField::Value {
                value: instance, authority: ProvenanceAuthority::HostObserved,
            } if !instance.token.is_empty())
    {
        return Err(PresetStateConnectError::BindingMismatch);
    }
    Ok(*provenance)
}

fn expect_ok(host: &mut PluginHost, command: HostCommand) -> Result<(), PresetStateConnectError> {
    match host
        .execute(command)
        .map_err(PresetStateConnectError::Host)?
    {
        HostReply::Ok => Ok(()),
        _ => Err(PresetStateConnectError::Host(HostError::PluginFailed)),
    }
}

fn current_parameters(
    host: &mut PluginHost,
    handle: PluginHandle,
) -> Result<ParameterSnapshot, PresetStateConnectError> {
    let mut notices = Vec::new();
    if host
        .drain_param_notices(handle, &mut notices)
        .map_err(PresetStateConnectError::Host)?
        != ReportDrain::Drained
    {
        return Err(PresetStateConnectError::ParametersUnavailable);
    }
    match host
        .execute(HostCommand::ReenumerateParameters { handle })
        .map_err(|error| match error {
            // A successful state hook can make authoritative enumeration
            // unavailable. Keep this stage distinct from RestoreState
            // rejection; other host/worker failures retain their reason.
            HostError::PluginFailed => PresetStateConnectError::ParametersUnavailable,
            other => PresetStateConnectError::Host(other),
        })? {
        HostReply::ParameterSnapshot {
            status: ParameterEnumerationStatus::Current(current),
        } => Ok(current),
        _ => Err(PresetStateConnectError::ParametersUnavailable),
    }
}

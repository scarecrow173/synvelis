//! Finite VST3 preset qualification; a successful report never authorizes
//! graph publication or the modification of a live plugin.

use std::io::Read;

mod apply;
pub use apply::{Vst3PresetApplyError, Vst3PresetApplyReceipt};

use ruviform_plugin_core::{
    LifecycleState, ParameterEnumerationStatus, ParameterSnapshot, PluginHandle,
};
use ruviform_plugin_host::{
    HostCommand, HostError, HostReply, OutOfProcessSpec, PluginHost, ReportDrain,
};
use ruviform_plugin_vst3::preset::{PresetError, decode_v1, encode_v1};
use synvelis_player::plugin_state::{PluginStateEndpoint, PluginStateHost};
use synvelis_project::{CaptureMode, PluginInstanceId, PluginStateCaptureError, PluginStatePort};

use super::{
    MAX_VSTPRESET_BYTES, VerifiedPresetTarget, Vst3PresetPreview, Vst3PresetPreviewError,
    exact_target, read_bounded, sha256_hex,
};
use crate::{
    SynvelisApp, composition::PluginStateCaptureComposition, plugin_registry::PluginRegistryEntry,
};

/// Refusal of an isolated candidate inspection, before any authored change.
#[derive(Debug)]
#[non_exhaustive]
pub enum Vst3PresetCandidateError {
    /// Existing selection, bounded input read, or preset format refused.
    Selection(Vst3PresetPreviewError),
    /// The preview no longer identifies the exact live selection/revision.
    SelectionChanged,
    /// The input or decoded state differs from the previewed bytes.
    InputChanged,
    /// No already-registered L1 route can safely isolate the candidate.
    NoIsolatedRoute,
    /// Old-state capture refused.
    Capture(PluginStateCaptureError),
    /// The caller did not supply a stable, non-processing state boundary.
    NotQuiescent,
    /// Host operation refused (on the live observation or isolated candidate).
    Host(HostError),
    /// The proposed layout cannot faithfully encode a captured state blob.
    StateFormat(PresetError),
    /// A captured state cannot be represented within the finite preset limit.
    StateTooLarge,
    /// An authoritative current parameter snapshot is unavailable.
    ParameterCapabilityUnavailable,
    /// The isolated candidate changes the live parameter contract.
    ParameterCapabilityChanged,
    /// The old state or its parameter snapshot changed during preparation.
    PreviousStateChanged,
    /// Candidate state did not serialize exactly as the decoded preset.
    CandidateReadbackMismatch,
    /// Explicit destruction of the candidate instance was not confirmed.
    CandidateCleanup(HostError),
}

/// Isolated, non-RT candidate qualification. The child has been retired;
/// this report is not a consent token, prepared graph, or state commit.
/// A later apply transaction must independently recheck every pin, prepare
/// an adoptable replacement, and atomically publish the project operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vst3PresetCandidateReport {
    /// Input and target identity inspected by this operation.
    pub preview: Vst3PresetPreview,
    /// Exact state bytes captured from the original at the stable boundary.
    pub previous_state_digest: String,
    /// Exact byte readback of the isolated candidate after restore.
    pub candidate_state_digest: String,
    /// Number of rows in the matching, authoritative parameter contract.
    pub parameter_count: usize,
}

type Error = Vst3PresetCandidateError;

impl VerifiedPresetTarget {
    fn matches_preview(&self, preview: &Vst3PresetPreview) -> bool {
        self.processor == preview.processor
            && self.instance_id == preview.instance_id
            && self.artifact_digest == preview.artifact_digest
            && self.component_class_id == preview.component_class_id
            && self.binding == preview.binding
            && self.host_instance == preview.host_instance
            && self.base_revision == preview.base_revision
    }

    fn endpoint(&self) -> PluginStateEndpoint {
        PluginStateEndpoint {
            processor: self.processor,
            handle: self.handle,
        }
    }
}

impl SynvelisApp {
    /// Explicitly inspects a candidate for an already selected, registered
    /// VST3. Only an existing L1 route may be used. It creates a separate
    /// Dedicated child, never restores or stops the selected live instance,
    /// and retires the candidate after verification. The caller must supply
    /// a non-processing boundary to capture the previous state exactly; a
    /// running or otherwise unverified instance is refused. No project,
    /// history, render cache, or filesystem save is modified.
    ///
    /// # Errors
    /// Stale selection/input, untrusted route, unverified previous state,
    /// candidate identity/restore/readback/capability divergence or a
    /// failed cleanup all refuse qualification. This is not apply authority.
    pub fn qualify_selected_vst3_preset(
        &self,
        selected: PluginInstanceId,
        registered: &PluginRegistryEntry,
        preview: &Vst3PresetPreview,
        input: impl Read,
    ) -> Result<Vst3PresetCandidateReport, Vst3PresetCandidateError> {
        if selected != preview.instance_id
            || self.workspace.session().controller().live_revision() != preview.base_revision
        {
            return Err(Error::SelectionChanged);
        }
        let (target, mut port) = self
            .bind_vst3_preset_target(selected, registered)
            .map_err(Error::Selection)?;
        if !target.matches_preview(preview) {
            return Err(Error::SelectionChanged);
        }
        let decoded = decode_pinned_input(preview, input)?;
        let composition = self
            .plugin_state_capture
            .as_ref()
            .ok_or(Error::SelectionChanged)?;
        let spec = composition
            .preset_candidate_route(&target.binding.descriptor)
            .ok_or(Error::NoIsolatedRoute)?;

        let before = capture_baseline(composition, &target, &mut port, preview)?;
        let candidate_digest =
            qualify_isolated(spec, registered, preview, &decoded, &before.parameters)?;
        // Never let a long-running isolated candidate authorize a changed
        // project, reattached instance, or changing original state.
        let (live, mut port) = self
            .bind_vst3_preset_target(selected, registered)
            .map_err(|_| Error::SelectionChanged)?;
        if live != target {
            return Err(Error::SelectionChanged);
        }
        let after = capture_baseline(composition, &target, &mut port, preview)?;
        if after != before {
            return Err(Error::PreviousStateChanged);
        }

        Ok(Vst3PresetCandidateReport {
            preview: preview.clone(),
            previous_state_digest: sha256_hex(&before.state),
            candidate_state_digest: candidate_digest,
            parameter_count: before.parameters.params().len(),
        })
    }
}

fn decode_pinned_input(preview: &Vst3PresetPreview, input: impl Read) -> Result<Vec<u8>, Error> {
    if !matches!(
        preview.proposed_layout,
        ruviform_plugin_vst3::preset::PresetLayout::Single
            | ruviform_plugin_vst3::preset::PresetLayout::Distributed
    ) {
        return Err(Error::Selection(Vst3PresetPreviewError::InvalidSelection));
    }
    let bytes = read_bounded(input).map_err(Error::Selection)?;
    if sha256_hex(&bytes) != preview.input_digest {
        return Err(Error::InputChanged);
    }
    let decoded = decode_v1(&bytes, preview.component_class_id, preview.proposed_layout)
        .map_err(Vst3PresetPreviewError::Decode)
        .map_err(Error::Selection)?;
    if sha256_hex(&decoded) != preview.decoded_state_digest {
        return Err(Error::InputChanged);
    }
    Ok(decoded)
}

#[derive(PartialEq)]
struct Baseline {
    state: Vec<u8>,
    parameters: ParameterSnapshot,
}

fn exact_state_framing(state: &[u8], preview: &Vst3PresetPreview) -> Result<(), Error> {
    let file = encode_v1(state, preview.component_class_id, preview.proposed_layout)
        .map_err(Error::StateFormat)?;
    if file.len() > MAX_VSTPRESET_BYTES {
        return Err(Error::StateTooLarge);
    }
    let bytes = decode_v1(&file, preview.component_class_id, preview.proposed_layout)
        .map_err(Error::StateFormat)?;
    if bytes != state {
        return Err(Error::CandidateReadbackMismatch);
    }
    Ok(())
}

fn capture_baseline(
    composition: &PluginStateCaptureComposition,
    target: &VerifiedPresetTarget,
    port: &mut PluginStateHost,
    preview: &Vst3PresetPreview,
) -> Result<Baseline, Error> {
    let endpoint = target.endpoint();
    let generation = target.binding.graph_generation;
    let lifecycle = composition
        .preset_target_lifecycle(generation, endpoint)
        .map_err(Error::Host)?;
    if !matches!(
        lifecycle,
        LifecycleState::Initialized | LifecycleState::Activated
    ) {
        // Do not enter a plugin state hook while audio is running; the
        // SDK's coherent ad-hoc capture is not coordinated Undo evidence.
        return Err(Error::NotQuiescent);
    }
    let ParameterEnumerationStatus::Current(parameters) = composition
        .preset_target_parameters(generation, endpoint)
        .map_err(Error::Host)?
    else {
        return Err(Error::ParameterCapabilityUnavailable);
    };
    let captured = port
        .capture(target.processor, CaptureMode::Quiescent)
        .map_err(Error::Capture)?;
    if !captured.achieved.exact_eligible()
        || captured.observation.processing
        || !captured.observation.stable_boundary
        || composition
            .preset_target_lifecycle(generation, endpoint)
            .map_err(Error::Host)?
            != lifecycle
    {
        return Err(Error::NotQuiescent);
    }
    if composition
        .preset_target_parameters(generation, endpoint)
        .map_err(Error::Host)?
        != ParameterEnumerationStatus::Current(parameters.clone())
    {
        return Err(Error::PreviousStateChanged);
    }
    exact_state_framing(&captured.blob, preview)?;
    Ok(Baseline {
        state: captured.blob,
        parameters,
    })
}

fn qualify_isolated(
    spec: OutOfProcessSpec,
    registered: &PluginRegistryEntry,
    preview: &Vst3PresetPreview,
    decoded: &[u8],
    parameters: &ParameterSnapshot,
) -> Result<String, Error> {
    let mut host = PluginHost::new();
    let plugin_id = spec.descriptor.id.to_owned();
    host.register_out_of_process(spec).map_err(Error::Host)?;
    let HostReply::Instantiated { handle } = host
        .execute(HostCommand::Instantiate { plugin_id })
        .map_err(Error::Host)?
    else {
        return Err(Error::Host(HostError::PluginFailed));
    };
    let result = verify_candidate(&mut host, handle, registered, preview, decoded, parameters);
    let destroy = host.execute(HostCommand::Destroy { handle });
    // A failure in the isolated candidate must never dispatch a rollback
    // to the original. Host Drop owns any remaining child on this path.
    let digest = result?;
    match destroy {
        Ok(HostReply::Ok) => Ok(digest),
        Ok(_) => Err(Error::CandidateCleanup(HostError::PluginFailed)),
        Err(error) => Err(Error::CandidateCleanup(error)),
    }
}

fn expect_ok(host: &mut PluginHost, command: HostCommand) -> Result<(), Error> {
    match host.execute(command).map_err(Error::Host)? {
        HostReply::Ok => Ok(()),
        _ => Err(Error::Host(HostError::PluginFailed)),
    }
}

fn verify_candidate(
    host: &mut PluginHost,
    handle: PluginHandle,
    registered: &PluginRegistryEntry,
    preview: &Vst3PresetPreview,
    decoded: &[u8],
    parameters: &ParameterSnapshot,
) -> Result<String, Error> {
    expect_ok(host, HostCommand::Initialize { handle })?;
    let HostReply::Provenance { provenance } = host
        .execute(HostCommand::QueryProvenance { handle })
        .map_err(Error::Host)?
    else {
        return Err(Error::Host(HostError::PluginFailed));
    };
    let (digest, class, _) = exact_target(registered, &provenance).map_err(Error::Selection)?;
    if digest != preview.artifact_digest || class != preview.component_class_id {
        return Err(Error::SelectionChanged);
    }
    expect_ok(
        host,
        HostCommand::RestoreState {
            handle,
            bytes: decoded.to_vec(),
        },
    )?;
    let mut notices = Vec::new();
    if host
        .drain_param_notices(handle, &mut notices)
        .map_err(Error::Host)?
        != ReportDrain::Drained
    {
        return Err(Error::ParameterCapabilityUnavailable);
    }
    let HostReply::ParameterSnapshot {
        status: ParameterEnumerationStatus::Current(current),
    } = host
        .execute(HostCommand::ReenumerateParameters { handle })
        .map_err(Error::Host)?
    else {
        return Err(Error::ParameterCapabilityUnavailable);
    };
    if current.params() != parameters.params() {
        return Err(Error::ParameterCapabilityChanged);
    }
    let HostReply::State { bytes } = host
        .execute(HostCommand::SaveState { handle })
        .map_err(Error::Host)?
    else {
        return Err(Error::Host(HostError::PluginFailed));
    };
    if bytes != decoded || host.lifecycle_state(handle) != Some(LifecycleState::Initialized) {
        return Err(Error::CandidateReadbackMismatch);
    }
    exact_state_framing(&bytes, preview)?;
    Ok(sha256_hex(&bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ruviform_plugin_core::{PluginDescriptor, PluginInstanceIdentity};
    use ruviform_plugin_vst3::preset::{PresetClassId, PresetLayout};
    use synvelis_project::{PluginStateBinding, ProcessorId, ProjectRevision};

    fn test_preview() -> (Vst3PresetPreview, Vec<u8>, Vec<u8>) {
        let class = PresetClassId([7; 16]);
        let mut state = 4u32.to_le_bytes().to_vec();
        state.extend_from_slice(b"comp");
        state.extend_from_slice(&0u32.to_le_bytes());
        let data = encode_v1(&state, class, PresetLayout::Single).unwrap();
        let preview = Vst3PresetPreview {
            processor: ProcessorId::new(1),
            instance_id: PluginInstanceId::new(2),
            artifact_digest: "1".repeat(64),
            component_class_id: class,
            proposed_layout: PresetLayout::Single,
            binding: PluginStateBinding {
                descriptor: "fixture".into(),
                version: "1".into(),
                capability_revision: 0,
                host_runtime_instance: "host".into(),
                graph_generation: 1,
            },
            host_instance: PluginInstanceIdentity {
                token: "instance".into(),
            },
            base_revision: ProjectRevision(1),
            input_digest: sha256_hex(&data),
            decoded_state_digest: sha256_hex(&state),
        };
        (preview, data, state)
    }

    #[test]
    fn bounded_candidate_input_is_redecoded_and_both_digests_pinned() {
        let (preview, data, state) = test_preview();
        assert_eq!(
            decode_pinned_input(&preview, data.as_slice()).unwrap(),
            state
        );
        let mut bad = data.clone();
        bad[0] ^= 1;
        assert!(matches!(
            decode_pinned_input(&preview, bad.as_slice()),
            Err(Error::InputChanged)
        ));
        let mut forged = preview.clone();
        forged.decoded_state_digest = "0".repeat(64);
        assert!(matches!(
            decode_pinned_input(&forged, data.as_slice()),
            Err(Error::InputChanged)
        ));
        // Distributed permits an absent controller by the SDK contract;
        // only a present controller chunk is incompatible with Single.
        let mut distributed_state = 4u32.to_le_bytes().to_vec();
        distributed_state.extend_from_slice(b"comp");
        distributed_state.extend_from_slice(&4u32.to_le_bytes());
        distributed_state.extend_from_slice(b"ctrl");
        let distributed = encode_v1(
            &distributed_state,
            preview.component_class_id,
            PresetLayout::Distributed,
        )
        .unwrap();
        let mut layout = preview.clone();
        layout.input_digest = sha256_hex(&distributed);
        layout.decoded_state_digest = sha256_hex(&distributed_state);
        assert!(matches!(
            decode_pinned_input(&layout, distributed.as_slice()),
            Err(Error::Selection(Vst3PresetPreviewError::Decode(_)))
        ));
        assert!(matches!(
            decode_pinned_input(
                &preview,
                std::io::repeat(0).take(MAX_VSTPRESET_BYTES as u64 + 1)
            ),
            Err(Error::Selection(Vst3PresetPreviewError::TooLarge))
        ));
    }

    #[test]
    fn candidate_route_cloning_keeps_registration_and_forces_dedicated() {
        // Separate route registration is non-RT. It is never obtained
        // from preset metadata (even if the original used Bundled).
        let descriptor = PluginDescriptor {
            id: "fixture",
            name: "fixture",
            vendor: "test",
            version: "1",
            features: &[],
        };
        let mut original = OutOfProcessSpec::new(descriptor, "not-launched".into());
        original.args.push("--example".into());
        original.command_timeout = std::time::Duration::from_secs(3);
        let route = crate::composition::dedicated_preset_route(&original);
        assert_eq!(route.descriptor, descriptor);
        assert_eq!(route.program, original.program);
        assert_eq!(route.args, original.args);
        assert_eq!(route.command_timeout, original.command_timeout);
        assert_eq!(
            route.isolation,
            ruviform_plugin_host::OutOfProcessIsolation::Dedicated
        );
        assert_eq!(
            original.isolation,
            ruviform_plugin_host::OutOfProcessIsolation::Bundled
        );
    }
}

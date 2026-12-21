//! Read-only, control-plane inspection of an explicitly selected VST3 preset.
//! Inspection never loads a plugin, restores a state, or authorizes a commit.

use std::io::{self, Read};

use ruviform_plugin_core::{
    PluginArtifactIdentity, PluginInstanceIdentity, PluginProvenance, ProvenanceAuthority,
    ProvenanceField,
};
use ruviform_plugin_host::HostError;
use ruviform_plugin_vst3::preset::{PresetClassId, PresetError, PresetLayout, decode_v1};
use synvelis_project::{
    PluginInstanceId, PluginStateBinding, PluginStatePort, ProcessorId, ProjectRevision,
};

use crate::app::SynvelisApp;
use crate::plugin_registry::{PluginArtifactFormat, PluginRegistryEntry};
use crate::revision::sha256_hex;

/// Product input limit, including the preset file header and chunk directory.
pub const MAX_VSTPRESET_BYTES: usize = 16 * 1024 * 1024;

/// Product-side refusal before any live state is changed.
#[derive(Debug)]
#[non_exhaustive]
pub enum Vst3PresetPreviewError {
    /// The selected stable instance is missing, ambiguous, or not currently attached.
    NotAttached,
    /// The registered artifact is not a VST3.
    WrongFormat,
    /// The authored identity, exact registered artifact, and live provenance disagree or are unknown.
    SelectionMismatch,
    /// The adapter's component identifier or caller's proposed topology is unsupported.
    InvalidSelection,
    /// Live provenance query refused.
    Host(HostError),
    /// The file reader failed.
    Read(io::Error),
    /// The complete input exceeded the product limit.
    TooLarge,
    /// The SDK rejected the format, component, topology, or chunks.
    Decode(PresetError),
}

/// Pinned observation to display before any future application decision.
/// Not a consent token. The proposed layout is supplied by the caller,
/// not attested by the pinned SDK; inspection cannot grant restore authority.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vst3PresetPreview {
    /// Semantic processor that owns the selection.
    pub processor: ProcessorId,
    /// Stable project instance explicitly selected by the caller.
    pub instance_id: PluginInstanceId,
    /// SHA-256 reported by both the registered adapter and live host.
    pub artifact_digest: String,
    /// Component class from the selected factory's descriptor, not a controller ID.
    pub component_class_id: PresetClassId,
    /// Proposed topology checked by the SDK decoder, not a live host observation.
    pub proposed_layout: PresetLayout,
    /// Exact active host binding, including attach generation.
    pub binding: PluginStateBinding,
    /// Host-observed instance identity for that live handle.
    pub host_instance: PluginInstanceIdentity,
    /// Monotonic project revision when the selection was inspected.
    pub base_revision: ProjectRevision,
    /// SHA-256 over the entire inspected input.
    pub input_digest: String,
    /// SHA-256 over the SDK's decoded opaque state.
    pub decoded_state_digest: String,
}

impl SynvelisApp {
    /// Inspects an explicitly chosen preset reader for an already registered
    /// and active instance. Must run outside the audio callback. The caller
    /// owns the file selection; this does not search paths or use the preset
    /// to discover which artifact to load. It never saves or restores state.
    ///
    /// # Errors
    /// Refuses a stale or unverified binding before reading, and rejects an
    /// unreadable, oversized, or unsupported VST3 preset without mutation.
    pub fn inspect_selected_vst3_preset(
        &self,
        selected: PluginInstanceId,
        registered: &PluginRegistryEntry,
        proposed_layout: PresetLayout,
        input: impl Read,
    ) -> Result<Vst3PresetPreview, Vst3PresetPreviewError> {
        use Vst3PresetPreviewError as E;

        if registered.format != PluginArtifactFormat::Vst3 {
            return Err(E::WrongFormat);
        }
        let controller = self.workspace.session().controller();
        let project = controller.live();
        let mut matches = project
            .plugin_instances
            .instances
            .iter()
            .filter(|(_, identity)| identity.id == selected);
        let (processor, identity) = matches.next().ok_or(E::NotAttached)?;
        if matches.next().is_some() {
            return Err(E::NotAttached);
        }
        if identity.plugin.descriptor != registered.descriptor.id
            || identity.plugin.version != registered.descriptor.version
        {
            return Err(E::SelectionMismatch);
        }
        let composition = self.plugin_state_capture.as_ref().ok_or(E::NotAttached)?;
        let bound = composition
            .bind_for_project(project)
            .ok_or(E::NotAttached)?;
        let mut endpoints = bound.endpoints.iter().filter(|e| e.processor == *processor);
        let endpoint = *endpoints.next().ok_or(E::NotAttached)?;
        if endpoints.next().is_some() {
            return Err(E::NotAttached);
        }
        let binding = bound.port.describe(*processor).ok_or(E::NotAttached)?;
        if binding.graph_generation != bound.generation
            || binding.descriptor != identity.plugin.descriptor
            || binding.version != identity.plugin.version
            || binding.capability_revision != identity.plugin.capability_revision
        {
            return Err(E::SelectionMismatch);
        }
        let provenance = composition
            .preset_target_provenance(bound.generation, endpoint)
            .map_err(E::Host)?;
        let (digest, class, live_instance) = exact_target(registered, &provenance)?;
        let (input_digest, decoded_state_digest) = inspect_input(input, class, proposed_layout)?;
        Ok(Vst3PresetPreview {
            processor: *processor,
            instance_id: selected,
            artifact_digest: digest.to_owned(),
            component_class_id: class,
            proposed_layout,
            binding,
            host_instance: live_instance.clone(),
            base_revision: controller.live_revision(),
            input_digest,
            decoded_state_digest,
        })
    }
}

fn verified<T>(value: &ProvenanceField<T>) -> Option<&T> {
    match value {
        ProvenanceField::Value {
            value,
            authority: ProvenanceAuthority::HostObserved | ProvenanceAuthority::ScanVerified,
        } => Some(value),
        _ => None,
    }
}

fn exact_target<'a>(
    registered: &'a PluginRegistryEntry,
    live: &'a PluginProvenance,
) -> Result<(&'a str, PresetClassId, &'a PluginInstanceIdentity), Vst3PresetPreviewError> {
    use Vst3PresetPreviewError as E;

    if registered.format != PluginArtifactFormat::Vst3 {
        return Err(E::WrongFormat);
    }
    let Some(PluginArtifactIdentity::BinarySha256(expected)) =
        registered.artifact_identity.as_ref()
    else {
        return Err(E::SelectionMismatch);
    };
    if expected.len() != 64
        || !expected
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(E::SelectionMismatch);
    }
    let live_descriptor = verified(&live.descriptor).ok_or(E::SelectionMismatch)?;
    if verified(&live.abi).map(String::as_str) != Some("vst3")
        || verified(&live.artifact) != registered.artifact_identity.as_ref()
        || live_descriptor.id != registered.descriptor.id
        || live_descriptor.version != registered.descriptor.version
    {
        return Err(E::SelectionMismatch);
    }
    let instance = verified(&live.instance).ok_or(E::SelectionMismatch)?;
    let component = component_class(registered.descriptor.id).ok_or(E::InvalidSelection)?;
    Ok((expected, component, instance))
}

fn component_class(native_id: &str) -> Option<PresetClassId> {
    let bytes = native_id.as_bytes();
    if bytes.len() != 32 {
        return None;
    }
    let mut native = [0; 16];
    for (slot, pair) in native.iter_mut().zip(bytes.as_chunks::<2>().0) {
        let digit = |v: u8| u8::try_from(char::from(v).to_digit(16)?).ok();
        *slot = (digit(pair[0])? << 4) | digit(pair[1])?;
    }
    // RF Vst3Library reports raw platform-order TUID. VST3 v1 files
    // refer to the component's canonical display GUID.
    Some(if cfg!(windows) {
        PresetClassId::from_com(native)
    } else {
        PresetClassId(native)
    })
}

fn inspect_input(
    input: impl Read,
    class: PresetClassId,
    layout: PresetLayout,
) -> Result<(String, String), Vst3PresetPreviewError> {
    use Vst3PresetPreviewError as E;

    if !matches!(layout, PresetLayout::Single | PresetLayout::Distributed) {
        return Err(E::InvalidSelection);
    }
    let mut bytes = Vec::new();
    input
        .take(MAX_VSTPRESET_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(E::Read)?;
    if bytes.len() > MAX_VSTPRESET_BYTES {
        return Err(E::TooLarge);
    }
    let decoded = decode_v1(&bytes, class, layout).map_err(E::Decode)?;
    Ok((sha256_hex(&bytes), sha256_hex(&decoded)))
}

#[cfg(test)]
mod tests;

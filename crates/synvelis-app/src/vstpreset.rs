//! Control-plane inspection and explicit `CreateNew` export for a selected VST3.
//! Preview and export never load a plugin, apply a state, or edit the project.
//! Explicit candidate qualification uses a separate registered L1 child, never the live instance.

use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::num::NonZeroU64;

use ruviform_io_file::{
    Durability, FileError, PublishFailure, PublishMode, PublishOptions, PublishParent,
    PublishReceipt,
};
use ruviform_plugin_core::{
    LifecycleState, PluginArtifactIdentity, PluginInstanceIdentity, PluginProvenance,
    ProvenanceAuthority, ProvenanceField,
};
use ruviform_plugin_host::{HostError, QuiescedCaptureError};
use ruviform_plugin_vst3::preset::{
    PresetClassId, PresetError, PresetLayout, decode_v1, encode_v1,
};
use synvelis_player::plugin_state::{PluginStateEndpoint, PluginStateHost};
use synvelis_project::{
    CaptureMode, PluginInstanceId, PluginStateBinding, PluginStateCapture, PluginStateCaptureError,
    PluginStatePort, ProcessorId, ProjectRevision,
};

use crate::app::SynvelisApp;
use crate::plugin_registry::{PluginArtifactFormat, PluginRegistryEntry};
use crate::revision::sha256_hex;

/// Product input limit, including the preset file header and chunk directory.
pub const MAX_VSTPRESET_BYTES: usize = 16 * 1024 * 1024;

mod candidate;
pub use candidate::{
    Vst3PresetApplyError, Vst3PresetApplyReceipt, Vst3PresetCandidateError,
    Vst3PresetCandidateReport,
};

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
    /// The manual owner's L1 child still has an unanswered audio submit.
    ProcessPending,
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

/// Point-in-time verification of a discarded, never-published graph.
/// This carries no old-state evidence or authority to apply a preset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vst3PresetGraphCheck {
    /// Content read back from the unplayed Dedicated candidate.
    pub digest: synvelis_project::ContentDigest,
    /// Generation still owned by the callback.
    pub active_generation: u64,
    /// Generation consumed by preparation and retired on the control side.
    pub discarded_generation: u64,
}

/// Typed refusal of an explicitly requested file export.
#[derive(Debug)]
#[non_exhaustive]
pub enum Vst3PresetExportError {
    /// Selection could not be verified against the live graph.
    Selection(Vst3PresetPreviewError),
    /// The existing instance did not provide a state capture.
    Capture(PluginStateCaptureError),
    /// Capture was not exact and stable; nothing was staged.
    NotQuiescent,
    /// The stopped `Processing` owner's correlated state capture refused.
    /// A pending read retains the SDK's actual uncertainty; no file was staged.
    QuiescedCapture(QuiescedCaptureError),
    /// The SDK refused to encode this state.
    Encode(PresetError),
    /// The complete encoded file exceeds the product bound.
    TooLarge,
    /// The selected directory/leaf or readback handle was unavailable.
    Stage(FileError),
    /// Writing the staged file failed.
    Write(io::Error),
    /// Reading or decoding the sealed staged file failed.
    Readback(Vst3PresetPreviewError),
    /// Staged bytes or decoded state differ from the captured evidence.
    ReadbackMismatch,
    /// The active selection or captured owner proof changed before publication.
    SelectionChanged,
    /// Publication failed. Preserve the SDK's actual effect and recovery evidence.
    Publish(Box<PublishFailure>),
}

/// Exact capture and publication receipt; no project or live state was applied.
#[derive(Debug)]
pub struct Vst3PresetExportReceipt {
    /// Selected stable instance.
    pub instance_id: PluginInstanceId,
    /// Revision at which the state was captured.
    pub base_revision: ProjectRevision,
    /// Digest of captured opaque bytes.
    pub captured_state_digest: String,
    /// Digest of the complete read-back file.
    pub file_digest: String,
    /// Filesystem effect and durability evidence.
    pub publication: PublishReceipt,
}

#[derive(PartialEq, Eq)]
struct VerifiedPresetTarget {
    processor: ProcessorId,
    instance_id: PluginInstanceId,
    artifact_digest: String,
    component_class_id: PresetClassId,
    binding: PluginStateBinding,
    handle: ruviform_plugin_core::PluginHandle,
    host_instance: PluginInstanceIdentity,
    base_revision: ProjectRevision,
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
        let (target, _) = self.bind_vst3_preset_target(selected, registered)?;
        let (input_digest, decoded_state_digest) =
            inspect_input(input, target.component_class_id, proposed_layout)?;
        Ok(Vst3PresetPreview {
            processor: target.processor,
            instance_id: target.instance_id,
            artifact_digest: target.artifact_digest,
            component_class_id: target.component_class_id,
            proposed_layout,
            binding: target.binding,
            host_instance: target.host_instance,
            base_revision: target.base_revision,
            input_digest,
            decoded_state_digest,
        })
    }

    /// Captures the selected existing VST3 at a host-observed stable boundary
    /// and explicitly saves to one new leaf under the caller-held directory.
    /// It does not stop audio, load a module, apply a state, or replace a file.
    /// The pinned SDK supports held publication on Linux only. The proposed
    /// topology is used for lossless encoding, not inferred from empty Cont.
    /// An ordinary stopped manual `Processing` owner requires a complete
    /// prior production control-report/notice drain and the existing
    /// exact owner/host-quiesced capture proof. This read-only selection
    /// operation never consumes those reports or drives a transport stop.
    ///
    /// # Errors
    /// Refuses an unverified binding, absent stable capture, changed selection,
    /// non-round-tripping state, or unavailable `CreateNew` publication.
    pub fn export_selected_vst3_preset(
        &self,
        selected: PluginInstanceId,
        registered: &PluginRegistryEntry,
        proposed_layout: PresetLayout,
        parent: &PublishParent,
        leaf: &OsStr,
    ) -> Result<Vst3PresetExportReceipt, Vst3PresetExportError> {
        use Vst3PresetExportError as E;

        if !matches!(
            proposed_layout,
            PresetLayout::Single | PresetLayout::Distributed
        ) {
            return Err(E::Selection(Vst3PresetPreviewError::InvalidSelection));
        }
        let (target, mut port) = self
            .bind_vst3_preset_target(selected, registered)
            .map_err(E::Selection)?;
        let composition = self
            .plugin_state_capture
            .as_ref()
            .ok_or(E::SelectionChanged)?;
        let lifecycle = composition
            .preset_target_lifecycle(
                target.binding.graph_generation,
                synvelis_player::plugin_state::PluginStateEndpoint {
                    processor: target.processor,
                    handle: target.handle,
                },
            )
            .map_err(|error| E::Selection(Vst3PresetPreviewError::Host(error)))?;
        if lifecycle == LifecycleState::Processing {
            return self.export_processing_vst3_preset(
                &target,
                registered,
                proposed_layout,
                parent,
                leaf,
            );
        }
        let capture = port
            .capture(target.processor, CaptureMode::Quiescent)
            .map_err(E::Capture)?;
        let (publication, file_digest) = publish_captured_preset(
            parent,
            leaf,
            &capture,
            target.component_class_id,
            proposed_layout,
            || {
                self.bind_vst3_preset_target(selected, registered)
                    .is_ok_and(|(live, _)| live == target)
            },
        )?;
        Ok(Vst3PresetExportReceipt {
            instance_id: target.instance_id,
            base_revision: target.base_revision,
            captured_state_digest: sha256_hex(&capture.blob),
            file_digest,
            publication,
        })
    }

    fn wait_for_manual_preset_audio(
        &self,
        endpoint: PluginStateEndpoint,
    ) -> Result<(), Vst3PresetPreviewError> {
        if self.routing_engine.is_none() {
            return Ok(());
        }
        let capture = self
            .plugin_state_capture
            .as_ref()
            .ok_or(Vst3PresetPreviewError::NotAttached)?;
        if !capture.wait_for_audio_completion(endpoint) {
            return Err(Vst3PresetPreviewError::ProcessPending);
        }
        Ok(())
    }

    fn bind_vst3_preset_target(
        &self,
        selected: PluginInstanceId,
        registered: &PluginRegistryEntry,
    ) -> Result<(VerifiedPresetTarget, PluginStateHost), Vst3PresetPreviewError> {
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
        self.wait_for_manual_preset_audio(endpoint)?;
        let provenance =
            if let (Some(crate::control_route::AppControlRoute::Split(control)), Some(reference)) =
                (self.control_route(), &identity.authored_state)
            {
                control
                    .with_control_dispatch(|dispatch| {
                        dispatch
                            .restored_preset_provenance(
                                bound.generation,
                                endpoint,
                                &composition.preset_host(),
                                reference,
                            )
                            .cloned()
                            .map(Box::new)
                    })
                    .flatten()
                    .ok_or(E::SelectionMismatch)?
            } else {
                composition
                    .preset_target_provenance(bound.generation, endpoint)
                    .map_err(E::Host)?
            };
        let (digest, class, live_instance) = exact_target(registered, &provenance)?;
        Ok((
            VerifiedPresetTarget {
                processor: *processor,
                instance_id: selected,
                artifact_digest: digest.to_owned(),
                component_class_id: class,
                binding,
                handle: endpoint.handle,
                host_instance: live_instance.clone(),
                base_revision: controller.live_revision(),
            },
            bound.port,
        ))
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
    // A scan can identify a class or binary shared by many simultaneously
    // loaded copies, but it cannot identify this active host handle.
    let ProvenanceField::Value {
        value: instance,
        authority: ProvenanceAuthority::HostObserved,
    } = &live.instance
    else {
        return Err(E::SelectionMismatch);
    };
    let component = component_class(registered.descriptor.id).ok_or(E::InvalidSelection)?;
    Ok((expected, component, instance))
}

fn component_class(native_id: &str) -> Option<PresetClassId> {
    PresetClassId::from_native_descriptor_id(native_id)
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
    let bytes = read_bounded(input)?;
    let decoded = decode_v1(&bytes, class, layout).map_err(E::Decode)?;
    Ok((sha256_hex(&bytes), sha256_hex(&decoded)))
}

fn read_bounded(input: impl Read) -> Result<Vec<u8>, Vst3PresetPreviewError> {
    use Vst3PresetPreviewError as E;
    let mut bytes = Vec::new();
    input
        .take(MAX_VSTPRESET_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(E::Read)?;
    if bytes.len() > MAX_VSTPRESET_BYTES {
        return Err(E::TooLarge);
    }
    Ok(bytes)
}

fn publish_captured_preset(
    parent: &PublishParent,
    leaf: &OsStr,
    capture: &PluginStateCapture,
    class: PresetClassId,
    layout: PresetLayout,
    still_selected: impl FnOnce() -> bool,
) -> Result<(PublishReceipt, String), Vst3PresetExportError> {
    use Vst3PresetExportError as E;

    if !capture.achieved.exact_eligible()
        || capture.observation.processing
        || !capture.observation.stable_boundary
    {
        return Err(E::NotQuiescent);
    }
    publish_verified_preset_state(parent, leaf, &capture.blob, class, layout, still_selected)
}

// Only the legacy stable-capture wrapper and the exact stopped
// Processing witness may enter this common held-publication path.
fn publish_verified_preset_state(
    parent: &PublishParent,
    leaf: &OsStr,
    state: &[u8],
    class: PresetClassId,
    layout: PresetLayout,
    still_selected: impl FnOnce() -> bool,
) -> Result<(PublishReceipt, String), Vst3PresetExportError> {
    use Vst3PresetExportError as E;

    let encoded = encode_v1(state, class, layout).map_err(E::Encode)?;
    if encoded.len() > MAX_VSTPRESET_BYTES {
        return Err(E::TooLarge);
    }
    let mut staged = parent
        .stage_create_new(
            leaf,
            NonZeroU64::new(MAX_VSTPRESET_BYTES as u64).expect("positive bound"),
        )
        .map_err(E::Stage)?;
    staged.write_all(&encoded).map_err(E::Write)?;
    let mut sealed = staged.seal();
    let readback = read_bounded(sealed.open_readback().map_err(E::Stage)?).map_err(E::Readback)?;
    let decoded = decode_v1(&readback, class, layout)
        .map_err(Vst3PresetPreviewError::Decode)
        .map_err(E::Readback)?;
    if readback != encoded || decoded != state {
        return Err(E::ReadbackMismatch);
    }
    if !still_selected() {
        return Err(E::SelectionChanged);
    }
    let digest = sha256_hex(&readback);
    let published = sealed
        .publish(PublishOptions::new(
            PublishMode::CreateNew,
            Durability::FileAndDirectorySync,
        ))
        .map_err(|error| E::Publish(Box::new(error)))?;
    Ok((published, digest))
}

#[cfg(test)]
mod tests;

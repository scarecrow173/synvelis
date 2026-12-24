//! Preset-state transaction for the currently supported manual control
//! boundary. No live `RestoreState`/`StopProcessing` is issued by this operation.

use std::{cell::RefCell, io::Read, rc::Rc};

use ruviform_plugin_core::{
    LifecycleState, ParameterEnumerationStatus, ParameterSnapshot, PluginHandle, PluginProvenance,
    ProvenanceAuthority, ProvenanceField,
};
use ruviform_plugin_host::{HostCommand, HostReply, PluginHost};
use ruviform_plugin_vst3::preset::{PresetClassId, PresetLayout};
use synvelis_project::{
    ContentDigest, Error as ProjectError, PluginInstanceId, PluginRef, ProcessorId,
    ProjectRevision, RoutingActivationReceipt,
    controller::PresetHistoryDirection,
    plugin_state::{DirectoryPluginStateStore, PluginStateStore, PluginStateStoreError},
    preset_state::{
        PluginPresetStateRef, PreparedPresetStateChange, PresetStateBlobError,
        Vst3PresetStateLayout, Vst3PresetStateTarget,
    },
};

use super::{Error, Vst3PresetCandidateError, capture_baseline, decode_pinned_input};
use crate::{
    SynvelisApp,
    plugin_registry::PluginRegistryEntry,
    vstpreset::{Vst3PresetPreview, read_bounded, sha256_hex},
};

/// Preset publication refusal. A post-publication RT/parameter observation
/// is separately attributed; it is not a precommit error or a rollback.
#[derive(Debug)]
#[non_exhaustive]
pub enum Vst3PresetApplyError {
    /// Only an existing manual stopped control/graph boundary is supported.
    UnsupportedBoundary,
    /// No bundle-local state store belongs to this Project.
    StoreUnavailable,
    /// The old plugin editor must be closed before instance replacement.
    EditorBusy,
    /// Existing bounded input/selection/isolated candidate qualification.
    Candidate(Vst3PresetCandidateError),
    /// Live selection/host generation no longer matches.
    SelectionChanged,
    /// CAS store refused immutable state verification.
    Store(PluginStateStoreError),
    /// Opaque state could not be staged or re-verified.
    Blob(PresetStateBlobError),
    /// Domain preparation/recheck failed without committing the Project.
    Domain(ProjectError),
    /// Current old instance bytes, lifecycle, or parameter contract changed.
    OldStateChanged,
    /// Prospective graph preparation or reserved precommit refused. The
    /// diagnostic retains the precise engine/Project refusal.
    Publication(String),
}

/// Non-RT Project commit + prepared publication, not yet RT activation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vst3PresetApplyReceipt {
    /// Stable semantic owner; its runtime instance may be replaced.
    pub processor: ProcessorId,
    /// Prior and new immutable state content.
    pub previous_digest: ContentDigest,
    /// New immutable state content.
    pub adopted_digest: ContentDigest,
    /// New Project revision.
    pub revision: ProjectRevision,
    /// Graph publication/activation evidence, not a fabricated RT acknowledgement.
    pub graph: RoutingActivationReceipt,
}

type ApplyError = Vst3PresetApplyError;

struct OldWitness {
    host: Rc<RefCell<PluginHost>>,
    handle: PluginHandle,
    lifecycle: LifecycleState,
    provenance: Box<PluginProvenance>,
    parameters: ParameterSnapshot,
    bytes: Vec<u8>,
}

impl OldWitness {
    fn unchanged(&self) -> Result<(), ProjectError> {
        // No SessionRoutingEngine method is called in a precommit: the
        // engine control owner already holds its exclusive RefCell borrow.
        // All provenance/handle/generation checks outside this witness are
        // performed by the pinned prepare and publish gate.
        let mut host = self.host.borrow_mut();
        if host.lifecycle_state(self.handle) != Some(self.lifecycle)
            || !matches!(
                host.execute(HostCommand::QueryProvenance { handle: self.handle }),
                Ok(HostReply::Provenance { provenance }) if provenance == self.provenance
            )
            || !matches!(
                host.execute(HostCommand::SaveState { handle: self.handle }),
                Ok(HostReply::State { bytes }) if bytes == self.bytes
            )
            || !matches!(
                host.execute(HostCommand::GetParameterSnapshot { handle: self.handle }),
                Ok(HostReply::ParameterSnapshot {
                    status: ParameterEnumerationStatus::Current(parameters),
                }) if parameters == self.parameters
            )
            || host.lifecycle_state(self.handle) != Some(self.lifecycle)
        {
            return Err(ProjectError::Validation(
                "preset predecessor changed".into(),
            ));
        }
        Ok(())
    }
}

fn preset_layout(layout: PresetLayout) -> Result<Vst3PresetStateLayout, ApplyError> {
    match layout {
        PresetLayout::Single => Ok(Vst3PresetStateLayout::Single),
        PresetLayout::Distributed => Ok(Vst3PresetStateLayout::Distributed),
        _ => Err(ApplyError::SelectionChanged),
    }
}

fn checked_artifact_digest(provenance: &PluginProvenance) -> Option<ContentDigest> {
    let ProvenanceField::Value {
        value: ruviform_plugin_core::PluginArtifactIdentity::BinarySha256(digest),
        authority: ProvenanceAuthority::HostObserved,
    } = &provenance.artifact
    else {
        return None;
    };
    format!("sha256:{digest}").parse().ok()
}

fn check_provenance(
    provenance: &PluginProvenance,
    target: &Vst3PresetStateTarget,
) -> Result<(), ApplyError> {
    if checked_artifact_digest(provenance) != Some(target.artifact_digest)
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
        } if descriptor.id == target.plugin.descriptor
            && descriptor.version == target.plugin.version
            && PresetClassId::from_native_descriptor_id(&descriptor.id) == Some(PresetClassId(target.class_id)))
        || !matches!(&provenance.instance, ProvenanceField::Value {
            value: instance, authority: ProvenanceAuthority::HostObserved,
        } if !instance.token.is_empty())
    {
        return Err(ApplyError::SelectionChanged);
    }
    Ok(())
}

impl SynvelisApp {
    fn manual_preset_boundary(&self) -> Result<crate::engine::SessionRoutingEngine, ApplyError> {
        let session = self.workspace.session();
        if self.recorder.active()
            || session.transport().playing
            || session.controller().snapshot_id_watermark() != session.project().id_watermark
        {
            return Err(ApplyError::UnsupportedBoundary);
        }
        self.routing_engine
            .clone()
            .ok_or(ApplyError::UnsupportedBoundary)
    }

    fn preset_store(&self) -> Result<DirectoryPluginStateStore, ApplyError> {
        self.store
            .as_ref()
            .ok_or(ApplyError::StoreUnavailable)?
            .plugin_state_store()
            .map_err(ApplyError::Store)
    }

    fn preset_editor_closed(&self, handle: PluginHandle) -> Result<(), ApplyError> {
        // A retired instance cannot keep a live native editor lease.
        // Conservatively reject every retained binding, including failed
        // or closed sessions awaiting explicit retirement.
        if self
            .ui
            .plugin_sessions
            .session_for_instance(handle)
            .is_some()
        {
            return Err(ApplyError::EditorBusy);
        }
        Ok(())
    }

    /// Apply an explicitly confirmed preview to the sole selected VST3
    /// on the existing manual, stopped, origin-aligned graph. The old
    /// owner must already be in a non-processing exact capture boundary;
    /// this operation never calls `StopProcessing` to create one. General
    /// processing-lifecycle and native split-callback capture remain
    /// refusals (synvelis#1461). No old instance is restored.
    ///
    /// # Errors
    /// Any stale preview, unsupported/non-quiescent boundary, invalid
    /// candidate, CAS or prepared-publication failure. Only a reserved
    /// graph publication callback may commit the new Project revision.
    pub fn apply_selected_vst3_preset(
        &mut self,
        selected: PluginInstanceId,
        registered: &PluginRegistryEntry,
        preview: &Vst3PresetPreview,
        input: impl Read,
    ) -> Result<Vst3PresetApplyReceipt, Vst3PresetApplyError> {
        let engine = self.manual_preset_boundary()?;
        let input = read_bounded(input)
            .map_err(Error::Selection)
            .map_err(ApplyError::Candidate)?;
        let (target, mut port) = self
            .bind_vst3_preset_target(selected, registered)
            .map_err(Error::Selection)
            .map_err(ApplyError::Candidate)?;
        self.preset_editor_closed(target.handle)?;
        let report = self
            .qualify_selected_vst3_preset(selected, registered, preview, input.as_slice())
            .map_err(ApplyError::Candidate)?;
        let decoded =
            decode_pinned_input(preview, input.as_slice()).map_err(ApplyError::Candidate)?;
        let composition = self
            .plugin_state_capture
            .as_ref()
            .ok_or(ApplyError::SelectionChanged)?;
        let endpoint = target.endpoint();
        let generation = target.binding.graph_generation;
        let lifecycle = composition
            .preset_target_lifecycle(generation, endpoint)
            .map_err(|error| ApplyError::Candidate(Error::Host(error)))?;
        let baseline = capture_baseline(composition, &target, &mut port, preview)
            .map_err(ApplyError::Candidate)?;
        if sha256_hex(&baseline.state) != report.previous_state_digest {
            return Err(ApplyError::OldStateChanged);
        }
        let provenance = composition
            .preset_target_provenance(generation, endpoint)
            .map_err(|error| ApplyError::Candidate(Error::Host(error)))?;
        let session = self.workspace.session();
        let authored = Vst3PresetStateTarget {
            project_id: session.project().project_id,
            processor: target.processor,
            instance: target.instance_id,
            plugin: PluginRef {
                descriptor: target.binding.descriptor,
                version: target.binding.version,
                capability_revision: target.binding.capability_revision,
            },
            artifact_digest: checked_artifact_digest(&provenance)
                .ok_or(ApplyError::SelectionChanged)?,
            class_id: target.component_class_id.0,
            layout: preset_layout(preview.proposed_layout)?,
        };
        check_provenance(&provenance, &authored)?;
        let old = OldWitness {
            host: composition.preset_host(),
            handle: target.handle,
            lifecycle,
            provenance,
            parameters: baseline.parameters,
            bytes: baseline.state,
        };
        let mut store = self.preset_store()?;
        let previous = PluginPresetStateRef::stage(&mut store, authored.clone(), &old.bytes)
            .map_err(ApplyError::Blob)?;
        let candidate = PluginPresetStateRef::stage(&mut store, authored, &decoded)
            .map_err(ApplyError::Blob)?;
        let previous_digest = previous.digest();
        let adopted_digest = candidate.digest();
        let prepared = PreparedPresetStateChange::prepare(
            self.workspace.session().controller(),
            preview.base_revision,
            previous,
            candidate,
            &store,
        )
        .map_err(ApplyError::Domain)?;
        let candidate = prepared.candidate().clone();
        let revision = prepared.next_revision();
        let graph = self.publish_preset_transaction(
            &engine,
            generation,
            target.processor,
            &candidate,
            revision,
            &old,
            |session| {
                session
                    .commit_prepared_preset_state(prepared, &store)
                    .map(|_| ())
            },
        )?;
        Ok(Vst3PresetApplyReceipt {
            processor: target.processor,
            previous_digest,
            adopted_digest,
            revision,
            graph,
        })
    }

    #[expect(clippy::too_many_arguments)] // pins and prospective Project cross one commit boundary
    fn publish_preset_transaction(
        &mut self,
        engine: &crate::engine::SessionRoutingEngine,
        generation: u64,
        processor: ProcessorId,
        candidate: &synvelis_project::Project,
        revision: ProjectRevision,
        old: &OldWitness,
        commit: impl FnOnce(&mut synvelis_workspace::ProjectSession) -> Result<(), ProjectError>,
    ) -> Result<RoutingActivationReceipt, ApplyError> {
        let session = self.workspace.session_mut();
        let current = session.project().clone();
        let base_revision = session.revision();
        let owner = session.controller().baseline_identity();
        let graph = engine
            .publish_prepared_preset(
                &current,
                base_revision,
                &owner,
                generation,
                processor,
                candidate,
                revision,
                || {
                    old.unchanged()?;
                    commit(session)
                },
            )
            .map_err(|error| ApplyError::Publication(format!("{error:?}")))?;
        session.notify_preset_publication();
        self.ui.controls.resync(session);
        // Do not run generic post-Undo manifest restoration over the
        // state that was already attached in the prepared generation.
        self.clear_prior_plugin_state_restore();
        Ok(graph)
    }

    pub(crate) fn adopt_preset_history(
        &mut self,
        direction: PresetHistoryDirection,
    ) -> Result<Option<Vst3PresetApplyReceipt>, Vst3PresetApplyError> {
        if !self
            .workspace
            .session()
            .controller()
            .preset_history_pending(direction)
        {
            return Ok(None);
        }
        let engine = self.manual_preset_boundary()?;
        let store = self.preset_store()?;
        let prepared = self
            .workspace
            .session()
            .controller()
            .prepare_preset_history_step(direction, &store)
            .map_err(ApplyError::Domain)?
            .ok_or(ApplyError::SelectionChanged)?;
        let processor = prepared.processor();
        let current = self.workspace.session().project();
        let previous = current
            .plugin_instances
            .instances
            .get(&processor)
            .and_then(|owner| owner.authored_state.as_ref())
            .ok_or(ApplyError::SelectionChanged)?;
        let previous_digest = previous.digest();
        let candidate = prepared.candidate().clone();
        let adopted_digest = candidate
            .plugin_instances
            .instances
            .get(&processor)
            .and_then(|owner| owner.authored_state.as_ref())
            .ok_or(ApplyError::SelectionChanged)?
            .digest();
        let revision = prepared.next_revision();
        let (generation, witness) = self.existing_preset_witness(previous, &store)?;
        let graph = self.publish_preset_transaction(
            &engine,
            generation,
            processor,
            &candidate,
            revision,
            &witness,
            |session| {
                session
                    .commit_prepared_preset_history(prepared, &store)
                    .map(|_| ())
            },
        )?;
        Ok(Some(Vst3PresetApplyReceipt {
            processor,
            previous_digest,
            adopted_digest,
            revision,
            graph,
        }))
    }

    fn existing_preset_witness(
        &self,
        state: &PluginPresetStateRef,
        store: &dyn PluginStateStore,
    ) -> Result<(u64, OldWitness), ApplyError> {
        let composition = self
            .plugin_state_capture
            .as_ref()
            .ok_or(ApplyError::SelectionChanged)?;
        let current = self.workspace.session().project();
        let binding = composition
            .bind_for_project(current)
            .ok_or(ApplyError::SelectionChanged)?;
        if !binding.coverage_issues.is_empty() || binding.endpoints.len() != 1 {
            return Err(ApplyError::UnsupportedBoundary);
        }
        let endpoint = binding.endpoints[0];
        if endpoint.processor != state.target().processor {
            return Err(ApplyError::SelectionChanged);
        }
        self.preset_editor_closed(endpoint.handle)?;
        let generation = binding.generation;
        let provenance = composition
            .preset_target_provenance(generation, endpoint)
            .map_err(|error| ApplyError::Candidate(Error::Host(error)))?;
        check_provenance(&provenance, state.target())?;
        let lifecycle = composition
            .preset_target_lifecycle(generation, endpoint)
            .map_err(|error| ApplyError::Candidate(Error::Host(error)))?;
        if !matches!(
            lifecycle,
            LifecycleState::Activated | LifecycleState::Processing
        ) {
            return Err(ApplyError::UnsupportedBoundary);
        }
        let ParameterEnumerationStatus::Current(parameters) = composition
            .preset_target_parameters(generation, endpoint)
            .map_err(|error| ApplyError::Candidate(Error::Host(error)))?
        else {
            return Err(ApplyError::OldStateChanged);
        };
        // This is a readback check of an already exact, pre-start-qualified
        // authored reference, not an exact capture of a Processing state.
        // No AdHoc result is relabeled Quiescent/Agreed.
        let bytes = state.read_verified(store).map_err(ApplyError::Blob)?;
        let witness = OldWitness {
            host: composition.preset_host(),
            handle: endpoint.handle,
            lifecycle,
            provenance,
            parameters,
            bytes,
        };
        witness
            .unchanged()
            .map_err(|_| ApplyError::OldStateChanged)?;
        Ok((generation, witness))
    }
}

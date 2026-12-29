//! Split and stopped manual preset transactions.
//! Neither restores or stops the active instance.

use std::{
    cell::RefCell,
    io::Read,
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use ruviform_plugin_core::{
    LifecycleState, ParameterEnumerationStatus, ParameterSnapshot, PluginHandle, PluginProvenance,
    ProvenanceAuthority, ProvenanceField,
};
use ruviform_plugin_host::{
    HostCommand, HostReply, PluginHost, QuiescedCaptureError, QuiescedCaptureWatermark,
    QuiescedStateCapture,
};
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

use super::{
    Error, Vst3PresetCandidateError, capture_baseline, decode_pinned_input, exact_state_framing,
    qualify_isolated,
};
use crate::{
    SynvelisApp,
    engine::StoppedPresetOwner,
    plugin_registry::PluginRegistryEntry,
    vstpreset::{Vst3PresetGraphCheck, Vst3PresetPreview, read_bounded, sha256_hex},
};

/// Preset publication refusal. A post-publication RT/parameter observation
/// is separately attributed; it is not a precommit error or a rollback.
#[derive(Debug)]
#[non_exhaustive]
pub enum Vst3PresetApplyError {
    /// The operation does not support the current control/graph boundary.
    UnsupportedBoundary,
    /// History cannot advance until the published preset is active.
    ActivationPending,
    /// The published preset lost its runner. A fresh graph is required
    /// before another history step can use this Project.
    ActivationFailed,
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
    /// The opt-in host quiesced proof failed; no state is promoted to eligible
    /// history merely because an ad-hoc state hook returned bytes.
    QuiescedCapture(QuiescedCaptureError),
    /// The unplayed split candidate failed graph preparation.
    GraphPreparation(synvelis_project::RoutingFault),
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

mod stopped_export;

enum PresetOwner {
    Manual(crate::SessionRoutingEngine),
    Split(crate::SessionRoutingControl),
}

struct OldWitness {
    host: Rc<RefCell<PluginHost>>,
    owner: StoppedPresetOwner,
    lifecycle: LifecycleState,
    provenance: Box<PluginProvenance>,
    parameters: ParameterSnapshot,
    bytes: Vec<u8>,
    // Keep the non-Clone proof object live. Taking into_bytes() would
    // consume the sole provenance for this actual Processing read.
    capture: Option<QuiescedStateCapture>,
}

impl OldWitness {
    fn unchanged(&self) -> Result<(), ProjectError> {
        // No SessionRoutingEngine method is called in a precommit: the
        // engine control owner already holds its exclusive RefCell borrow.
        // All provenance/handle/generation checks outside this witness are
        // performed by the pinned prepare and publish gate.
        let mut host = self.host.borrow_mut();
        let handle = self.owner.endpoint.handle;
        if let Some(capture) = self.capture.as_ref() {
            // Any normal target command, even a Query/Save, invalidates
            // this proof. Only the host's dedicated revalidation is allowed
            // after capture while our exclusive manual owner is held.
            if host.lifecycle_state(handle) != Some(self.lifecycle)
                || !host
                    .revalidate_quiesced_capture(handle, capture.proof())
                    .map_err(|error| ProjectError::Validation(error.to_string()))?
            {
                return Err(ProjectError::Validation(
                    "preset predecessor quiesced proof changed".into(),
                ));
            }
            return Ok(());
        }
        if host.lifecycle_state(handle) != Some(self.lifecycle)
            || !matches!(
                host.execute(HostCommand::QueryProvenance { handle }),
                Ok(HostReply::Provenance { provenance }) if provenance == self.provenance
            )
            || !matches!(
                host.execute(HostCommand::SaveState { handle }),
                Ok(HostReply::State { bytes }) if bytes == self.bytes
            )
            || !matches!(
                host.execute(HostCommand::GetParameterSnapshot { handle }),
                Ok(HostReply::ParameterSnapshot {
                    status: ParameterEnumerationStatus::Current(parameters),
                }) if parameters == self.parameters
            )
            || host.lifecycle_state(handle) != Some(self.lifecycle)
        {
            return Err(ProjectError::Validation(
                "preset predecessor changed".into(),
            ));
        }
        Ok(())
    }
}

// Independent physical-call accounting is supplied by the ordinary
// consumer outcome drain. A settled doorbell is not an audible result;
// defined startup warmup counts as a physical call, not Observed audio.
fn settled_host_watermark(calls: u64, watermark: QuiescedCaptureWatermark) -> bool {
    let losses = [
        watermark.child_rejected,
        watermark.child_process_error,
        watermark.never_rung,
        watermark.abandoned,
        watermark.lost_results,
        watermark.backpressure_drops,
        watermark.capture_denials,
    ];
    calls > 0
        && watermark.calls == calls
        && watermark.submitted == calls
        && watermark.settled == calls
        && watermark.child_completed == calls
        && losses.iter().all(|loss| *loss == 0)
        && watermark.last_submitted.is_some()
        && watermark.last_submitted == watermark.last_child_completed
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
    /// Build and verify a replacement graph for one active split attachment
    /// from a previously staged VST3 state reference. Non-RT only. The
    /// candidate is destroyed before return and the returned build generation
    /// is diagnostic only. No old state is captured, no history is committed
    /// and the callback continues to own the original plan and cursor.
    /// A non-RT helper services prefetch and retirement while the
    /// control owner connects the isolated instance.
    ///
    /// # Errors
    /// Rejects a stale selection, unsupported project, missing or corrupt
    /// blob, failed restore, incompatible graph or changed parameter contract.
    pub fn check_live_vst3_preset_graph(
        &self,
        revision: ProjectRevision,
        generation: u64,
        token: ruviform_audio_plugin_bridge::EndpointDetachToken,
        state: &PluginPresetStateRef,
    ) -> Result<Vst3PresetGraphCheck, Vst3PresetApplyError> {
        let Some(crate::control_route::AppControlRoute::Split(control)) = self.control_route()
        else {
            return Err(ApplyError::UnsupportedBoundary);
        };
        let session = self.workspace.session();
        let current = session.project();
        let target = state.target();
        if session.revision() != revision
            || target.project_id != current.project_id
            || control.control_endpoint_detach_token(target.processor) != Some(token)
        {
            return Err(ApplyError::SelectionChanged);
        }
        let [endpoint] = control.plugin_state_handles(generation)[..] else {
            return Err(ApplyError::SelectionChanged);
        };
        if endpoint.processor != target.processor {
            return Err(ApplyError::SelectionChanged);
        }
        self.preset_editor_closed(endpoint.handle)?;
        let composition = self
            .plugin_state_capture
            .as_ref()
            .ok_or(ApplyError::SelectionChanged)?;
        if composition.preset_target_lifecycle(generation, endpoint)
            != Ok(LifecycleState::Processing)
        {
            return Err(ApplyError::SelectionChanged);
        }
        let mut candidate = current.clone();
        let instance = candidate
            .plugin_instances
            .instances
            .get_mut(&target.processor)
            .ok_or(ApplyError::SelectionChanged)?;
        if instance.id != target.instance
            || instance.plugin != target.plugin
            || instance
                .authored_state
                .as_ref()
                .is_some_and(|prior| prior.target() != target)
        {
            return Err(ApplyError::SelectionChanged);
        }
        instance.authored_state = Some(state.clone());
        candidate
            .validate_references()
            .map_err(ApplyError::Domain)?;
        let store = self
            .store
            .as_ref()
            .ok_or(ApplyError::StoreUnavailable)?
            .plugin_state_read_view();
        let discarded_generation = control
            .check_split_preset_graph(
                session.controller(),
                generation,
                endpoint,
                &candidate,
                &composition.preset_host(),
            )
            .map_err(|error| match error {
                crate::engine::PresetPublicationError::Routing(
                    synvelis_player::routing_engine::RoutingPrecommitError::Routing(fault),
                ) => ApplyError::GraphPreparation(fault),
                other => ApplyError::Publication(other.to_string()),
            })?;
        // The immutable address may have disappeared or been corrupted
        // while the child restored its own copy.
        state.read_verified(&store).map_err(ApplyError::Blob)?;
        Ok(Vst3PresetGraphCheck {
            digest: state.digest(),
            active_generation: generation,
            discarded_generation,
        })
    }

    fn preset_owner(&self, processor: ProcessorId) -> Result<PresetOwner, ApplyError> {
        let session = self.workspace.session();
        if let Some(crate::control_route::AppControlRoute::Split(control)) = self.control_route() {
            if self.recorder.active()
                || !session.transport().playing
                || session.controller().snapshot_id_watermark() != session.project().id_watermark
                || session
                    .project()
                    .plugin_instances
                    .instances
                    .get(&processor)
                    .is_none_or(|owner| owner.authored_state.is_none())
            {
                return Err(ApplyError::UnsupportedBoundary);
            }
            return Ok(PresetOwner::Split(control.clone()));
        }
        self.manual_preset_boundary().map(PresetOwner::Manual)
    }

    fn manual_preset_boundary(&self) -> Result<crate::engine::SessionRoutingEngine, ApplyError> {
        let session = self.workspace.session();
        if self.recorder.active()
            || session.transport().playing
            || session.control().playback().status != synvelis_workspace::PlaybackStatus::Stopped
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

    fn drain_preset_receipts(
        &mut self,
        engine: &crate::engine::SessionRoutingEngine,
    ) -> Result<(), ApplyError> {
        // The UI pump keeps the last observation when a drain cannot run.
        // Adoption needs a new pass on the actual attached owner.
        let host = self
            .plugin_state_capture
            .as_ref()
            .ok_or(ApplyError::SelectionChanged)?
            .preset_host();
        let drain = self
            .control_report_drain
            .as_ref()
            .filter(|drain| drain.is_for_host(&host))
            .ok_or(ApplyError::UnsupportedBoundary)?;
        let pass = engine
            .control_drain_reports_with_project(drain, self.workspace.session().project())
            .ok_or(ApplyError::UnsupportedBoundary)?;
        self.ui.last_control_notice_drain = Some(pass.param_notices);
        self.note_control_drain(pass.report);
        let _ = self.drain_control_observations();
        Ok(())
    }

    fn stopped_preset_observations_ready(&self, generation: u64) -> bool {
        let nodes = self.workspace.session().project().routing.processors.len();
        let report = &self.ui.last_control_drain;
        let outcomes = &report.process_outcomes;
        report.attached
            && report.generation == generation
            && !report.generation_gated
            && !report.inactive_gated
            && report.drained == nodes
            && report.failed == 0
            && report.unavailable == 0
            && report.unrouted == 0
            && report.errors.is_empty()
            && outcomes.attached
            && outcomes.generation == Some(generation)
            && !outcomes.generation_gated
            && !outcomes.inactive_gated
            && outcomes.nodes_drained == nodes
            && self
                .ui
                .last_control_notice_drain
                .as_ref()
                .is_some_and(|notice| {
                    notice.attached
                        && notice.generation == generation
                        && !notice.generation_gated
                        && !notice.inactive_gated
                        && notice.drained == nodes
                        && notice.failed == 0
                        && notice.unavailable == 0
                        && notice.unrouted == 0
                        && notice.errors.is_empty()
                        && notice.authority_changed.is_empty()
                })
    }

    fn capture_processing_witness(
        &self,
        engine: &crate::engine::SessionRoutingEngine,
        generation: u64,
        endpoint: synvelis_player::plugin_state::PluginStateEndpoint,
        provenance: Box<PluginProvenance>,
        cancel: &AtomicBool,
    ) -> Result<OldWitness, ApplyError> {
        if !self.stopped_preset_observations_ready(generation) {
            return Err(ApplyError::UnsupportedBoundary);
        }
        let session = self.workspace.session();
        let baseline = session.controller().baseline_identity();
        let (owner, control) = engine
            .quiescent_preset_capture_evidence(
                session.project(),
                session.revision(),
                &baseline,
                generation,
                endpoint.processor,
                endpoint.handle,
            )
            .map_err(|_| ApplyError::UnsupportedBoundary)?;
        let composition = self
            .plugin_state_capture
            .as_ref()
            .ok_or(ApplyError::SelectionChanged)?;
        let owner_host = composition.preset_host();
        let capture = {
            let mut host = owner_host.borrow_mut();
            let ticket = host
                .prepare_quiesced_state_capture(endpoint.handle, control.endpoint)
                .map_err(ApplyError::QuiescedCapture)?;
            let capture = host
                .capture_quiesced_state(endpoint.handle, ticket, Duration::from_secs(5), cancel)
                .map_err(ApplyError::QuiescedCapture)?;
            if capture.proof().endpoint() != control.endpoint
                || !settled_host_watermark(control.physical_calls, capture.proof().watermark())
                || !host
                    .revalidate_quiesced_capture(endpoint.handle, capture.proof())
                    .map_err(ApplyError::QuiescedCapture)?
            {
                return Err(ApplyError::QuiescedCapture(
                    QuiescedCaptureError::ReceiptBoundary,
                ));
            }
            capture
        };
        Ok(OldWitness {
            host: owner_host,
            owner,
            lifecycle: LifecycleState::Processing,
            provenance,
            parameters: capture.parameters().clone(),
            bytes: capture.bytes().to_vec(),
            capture: Some(capture),
        })
    }

    /// Apply an explicitly confirmed preview to the sole selected VST3
    /// at its current frame. Stopped manual owners capture an exact
    /// predecessor. A playing split owner can replace an already restored
    /// authored preset on a static graph with no intervening control plan.
    /// Direct playbacks keep their individual source windows and cursors.
    /// Its Undo restores that authored state, not private playback history.
    /// The callback starts the replacement's own latency warmup.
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
        self.apply_selected_vst3_preset_with_cancel(
            selected,
            registered,
            preview,
            input,
            &AtomicBool::new(false),
        )
    }

    /// Same finite transaction with an explicit cancellation token. The
    /// token is observed before admission, during the bounded Processing
    /// capture, and again before the reserved commit. Cancellation
    /// after publication does not roll back an already committed Project.
    ///
    /// # Errors
    /// Same as `apply_selected_vst3_preset`, including a typed cancelled
    /// or outstanding correlated read refusal.
    #[expect(clippy::too_many_lines)] // bounded input, exact ownership, capture and commit in one operation
    pub fn apply_selected_vst3_preset_with_cancel(
        &mut self,
        selected: PluginInstanceId,
        registered: &PluginRegistryEntry,
        preview: &Vst3PresetPreview,
        input: impl Read,
        cancel: &AtomicBool,
    ) -> Result<Vst3PresetApplyReceipt, Vst3PresetApplyError> {
        let owner = self.preset_owner(preview.processor)?;
        if cancel.load(Ordering::Acquire) {
            return Err(ApplyError::QuiescedCapture(QuiescedCaptureError::Cancelled));
        }
        let input = read_bounded(input)
            .map_err(Error::Selection)
            .map_err(ApplyError::Candidate)?;
        let (target, mut port) = self
            .bind_vst3_preset_target(selected, registered)
            .map_err(Error::Selection)
            .map_err(ApplyError::Candidate)?;
        if selected != preview.instance_id
            || self.workspace.session().controller().live_revision() != preview.base_revision
            || !target.matches_preview(preview)
        {
            return Err(ApplyError::SelectionChanged);
        }
        self.preset_editor_closed(target.handle)?;
        let decoded =
            decode_pinned_input(preview, input.as_slice()).map_err(ApplyError::Candidate)?;
        let endpoint = target.endpoint();
        let generation = target.binding.graph_generation;
        let engine = match owner {
            PresetOwner::Manual(engine) => engine,
            PresetOwner::Split(control) => {
                return self.apply_live_preset(&control, preview, &decoded, cancel);
            }
        };
        if synvelis_player::RoutingControlDispatch::supports_stopped_targeted_preset(
            self.workspace.session().project(),
            target.processor,
        ) {
            for endpoint in engine.plugin_state_handles(generation) {
                self.preset_editor_closed(endpoint.handle)?;
            }
        }
        let lifecycle = self
            .plugin_state_capture
            .as_ref()
            .ok_or(ApplyError::SelectionChanged)?
            .preset_target_lifecycle(generation, endpoint)
            .map_err(|error| ApplyError::Candidate(Error::Host(error)))?;
        if lifecycle == LifecycleState::Processing {
            // Consume observations only through the existing production
            // drains, publishing the same diagnostics as ui_pump. Every
            // ordinary target command occurs before the proof is minted.
            self.drain_preset_receipts(&engine)?;
            let (live, _) = self
                .bind_vst3_preset_target(selected, registered)
                .map_err(|_| ApplyError::SelectionChanged)?;
            if live != target {
                return Err(ApplyError::SelectionChanged);
            }
        }
        let composition = self
            .plugin_state_capture
            .as_ref()
            .ok_or(ApplyError::SelectionChanged)?;
        let old = if lifecycle == LifecycleState::Processing {
            let spec = composition
                .preset_candidate_route(&target.binding.descriptor)
                .ok_or(ApplyError::Candidate(Error::NoIsolatedRoute))?;
            let provenance = composition
                .preset_target_provenance(generation, endpoint)
                .map_err(|error| ApplyError::Candidate(Error::Host(error)))?;
            let witness =
                self.capture_processing_witness(&engine, generation, endpoint, provenance, cancel)?;
            exact_state_framing(&witness.bytes, preview).map_err(ApplyError::Candidate)?;
            let readback =
                qualify_isolated(spec, registered, preview, &decoded, &witness.parameters)
                    .map_err(ApplyError::Candidate)?;
            if readback != preview.decoded_state_digest {
                return Err(ApplyError::Candidate(Error::CandidateReadbackMismatch));
            }
            witness
                .unchanged()
                .map_err(|_| ApplyError::OldStateChanged)?;
            witness
        } else {
            if !engine.stopped_at_origin() {
                return Err(ApplyError::UnsupportedBoundary);
            }
            // The original non-processing exact qualification remains
            // independent. No existing quality label is redefined.
            let report = self
                .qualify_selected_vst3_preset(selected, registered, preview, input.as_slice())
                .map_err(ApplyError::Candidate)?;
            let baseline = capture_baseline(composition, &target, &mut port, preview)
                .map_err(ApplyError::Candidate)?;
            if sha256_hex(&baseline.state) != report.previous_state_digest {
                return Err(ApplyError::OldStateChanged);
            }
            let provenance = composition
                .preset_target_provenance(generation, endpoint)
                .map_err(|error| ApplyError::Candidate(Error::Host(error)))?;
            OldWitness {
                host: composition.preset_host(),
                owner: StoppedPresetOwner {
                    endpoint,
                    cursor: 0,
                },
                lifecycle,
                provenance,
                parameters: baseline.parameters,
                bytes: baseline.state,
                capture: None,
            }
        };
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
            artifact_digest: checked_artifact_digest(&old.provenance)
                .ok_or(ApplyError::SelectionChanged)?,
            class_id: target.component_class_id.0,
            layout: preset_layout(preview.proposed_layout)?,
        };
        check_provenance(&old.provenance, &authored)?;
        let mut store = self.preset_store()?;
        let previous = PluginPresetStateRef::stage(&mut store, authored, &old.bytes)
            .map_err(ApplyError::Blob)?;
        let previous_digest = previous.digest();
        let (prepared, adopted_digest) =
            self.prepare_preset_change(&mut store, previous, preview, &decoded)?;
        let candidate = prepared.candidate().clone();
        let revision = prepared.next_revision();
        let graph = self.publish_preset_transaction(
            &engine,
            generation,
            target.processor,
            &candidate,
            revision,
            &old,
            cancel,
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

    fn prepare_preset_change(
        &self,
        store: &mut DirectoryPluginStateStore,
        previous: PluginPresetStateRef,
        preview: &Vst3PresetPreview,
        decoded: &[u8],
    ) -> Result<(PreparedPresetStateChange, ContentDigest), ApplyError> {
        let target = previous.target();
        if target.layout != preset_layout(preview.proposed_layout)?
            || target.class_id != preview.component_class_id.0
            || target.artifact_digest.to_string() != format!("sha256:{}", preview.artifact_digest)
        {
            return Err(ApplyError::SelectionChanged);
        }
        let state = PluginPresetStateRef::stage(store, target.clone(), decoded)
            .map_err(ApplyError::Blob)?;
        let adopted_digest = state.digest();
        let prepared = PreparedPresetStateChange::prepare(
            self.workspace.session().controller(),
            preview.base_revision,
            previous,
            state,
            store,
        )
        .map_err(ApplyError::Domain)?;
        Ok((prepared, adopted_digest))
    }

    fn apply_live_preset(
        &mut self,
        control: &crate::SessionRoutingControl,
        preview: &Vst3PresetPreview,
        decoded: &[u8],
        cancel: &AtomicBool,
    ) -> Result<Vst3PresetApplyReceipt, ApplyError> {
        let processor = preview.processor;
        let controller = self.workspace.session().controller();
        let previous = controller.live().plugin_instances.instances[&processor]
            .authored_state
            .clone()
            .ok_or(ApplyError::UnsupportedBoundary)?;
        let mut store = self.preset_store()?;
        let (prepared, adopted_digest) =
            self.prepare_preset_change(&mut store, previous.clone(), preview, decoded)?;
        let revision = prepared.next_revision();
        let graph = self.publish_live_preset(
            control,
            &previous,
            &prepared.candidate().clone(),
            |session| {
                if cancel.load(Ordering::Acquire) {
                    return Err(ProjectError::Validation(
                        "preset transaction cancelled".into(),
                    ));
                }
                session
                    .commit_prepared_preset_state(prepared, &store)
                    .map(|_| ())
            },
        )?;
        Ok(Vst3PresetApplyReceipt {
            processor,
            previous_digest: previous.digest(),
            adopted_digest,
            revision,
            graph,
        })
    }

    fn publish_live_preset(
        &mut self,
        control: &crate::SessionRoutingControl,
        previous: &PluginPresetStateRef,
        candidate: &synvelis_project::Project,
        commit: impl FnOnce(&mut synvelis_workspace::ProjectSession) -> Result<(), ProjectError>,
    ) -> Result<RoutingActivationReceipt, ApplyError> {
        let composition = self
            .plugin_state_capture
            .as_ref()
            .ok_or(ApplyError::SelectionChanged)?;
        let host = composition.preset_host();
        let generation = control.rt_status().active_generation;
        let [endpoint] = control.plugin_state_handles(generation)[..] else {
            return Err(ApplyError::SelectionChanged);
        };
        if endpoint.processor != previous.target().processor
            || composition.preset_target_lifecycle(generation, endpoint)
                != Ok(LifecycleState::Processing)
            || control.with_control_dispatch(|dispatch| {
                dispatch
                    .restored_preset_provenance(generation, endpoint, &host, previous)
                    .is_some()
            }) != Some(true)
        {
            return Err(ApplyError::SelectionChanged);
        }
        self.preset_editor_closed(endpoint.handle)?;
        let graph = control
            .publish_split_preset(
                self.workspace.session_mut(),
                generation,
                endpoint,
                candidate,
                &host,
                commit,
            )
            .map_err(|error| ApplyError::Publication(format!("{error:?}")))?;
        self.finish_preset_publication();
        Ok(graph)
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
        cancel: &AtomicBool,
        commit: impl FnOnce(&mut synvelis_workspace::ProjectSession) -> Result<(), ProjectError>,
    ) -> Result<RoutingActivationReceipt, ApplyError> {
        let session = self.workspace.session_mut();
        let current = session.project().clone();
        let base_revision = session.revision();
        let owner = session.controller().baseline_identity();
        let precommit = || {
            if cancel.load(Ordering::Acquire) {
                return Err(ProjectError::Validation(
                    "preset transaction cancelled".into(),
                ));
            }
            old.unchanged()?;
            commit(session)
        };
        let graph = if synvelis_player::RoutingControlDispatch::supports_stopped_targeted_preset(
            &current, processor,
        ) {
            engine.publish_prepared_targeted_preset(
                &current,
                base_revision,
                &owner,
                generation,
                processor,
                candidate,
                revision,
                &old.host,
                old.capture
                    .as_ref()
                    .ok_or(ApplyError::UnsupportedBoundary)?,
                precommit,
            )
        } else {
            engine.publish_prepared_preset(
                &current,
                base_revision,
                &owner,
                generation,
                old.owner,
                candidate,
                revision,
                &old.host,
                &old.parameters,
                precommit,
            )
        }
        .map_err(|error| ApplyError::Publication(format!("{error:?}")))?;
        self.finish_preset_publication();
        Ok(graph)
    }

    fn finish_preset_publication(&mut self) {
        let session = self.workspace.session_mut();
        session.notify_preset_publication();
        self.ui.controls.resync(session);
        // Do not run generic post-Undo manifest restoration over the
        // state that was already attached in the prepared generation.
        self.clear_prior_plugin_state_restore();
    }

    pub(crate) fn adopt_preset_history(
        &mut self,
        direction: PresetHistoryDirection,
    ) -> Result<Option<Vst3PresetApplyReceipt>, Vst3PresetApplyError> {
        let controller = self.workspace.session().controller();
        let candidate = match direction {
            PresetHistoryDirection::Undo => controller.undo_candidate(),
            PresetHistoryDirection::Redo => controller.redo_candidate(),
        };
        if candidate.is_none() {
            return Ok(None);
        }
        // Undo can expose an ordinary edit on top of the stack. Its
        // rebuild must not supersede a pending or failed preset activation.
        if let Some(result) = self.control_route().and_then(|route| {
            route.with_dispatch(|dispatch| {
                if dispatch.preset_activation_failed() {
                    Err(ApplyError::ActivationFailed)
                } else if dispatch.preset_activation_pending() {
                    Err(ApplyError::ActivationPending)
                } else {
                    Ok(())
                }
            })
        }) {
            result?;
        }
        if !controller.preset_history_pending(direction) {
            return Ok(None);
        }
        let store = self.preset_store()?;
        let prepared = controller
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
            .cloned()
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
        let commit = |session: &mut synvelis_workspace::ProjectSession| {
            session
                .commit_prepared_preset_history(prepared, &store)
                .map(|_| ())
        };
        let graph = match self.preset_owner(processor)? {
            PresetOwner::Split(control) => {
                self.publish_live_preset(&control, &previous, &candidate, commit)?
            }
            PresetOwner::Manual(engine) => {
                let cancel = AtomicBool::new(false);
                let (generation, witness) =
                    self.existing_preset_witness(&engine, &previous, &store, &cancel)?;
                self.publish_preset_transaction(
                    &engine, generation, processor, &candidate, revision, &witness, &cancel, commit,
                )?
            }
        };
        Ok(Some(Vst3PresetApplyReceipt {
            processor,
            previous_digest,
            adopted_digest,
            revision,
            graph,
        }))
    }

    fn existing_preset_witness(
        &mut self,
        engine: &crate::engine::SessionRoutingEngine,
        state: &PluginPresetStateRef,
        store: &dyn PluginStateStore,
        cancel: &AtomicBool,
    ) -> Result<(u64, OldWitness), ApplyError> {
        let current = self.workspace.session().project();
        let binding = self
            .plugin_state_capture
            .as_ref()
            .ok_or(ApplyError::SelectionChanged)?
            .bind_for_project(current)
            .ok_or(ApplyError::SelectionChanged)?;
        let targeted = synvelis_player::RoutingControlDispatch::supports_stopped_targeted_preset(
            current,
            state.target().processor,
        );
        if !binding.coverage_issues.is_empty()
            || binding.endpoints.len() != if targeted { 2 } else { 1 }
        {
            return Err(ApplyError::UnsupportedBoundary);
        }
        let mut endpoints = binding
            .endpoints
            .iter()
            .filter(|endpoint| endpoint.processor == state.target().processor);
        let endpoint = *endpoints.next().ok_or(ApplyError::SelectionChanged)?;
        if endpoints.next().is_some() {
            return Err(ApplyError::SelectionChanged);
        }
        if targeted {
            for endpoint in &binding.endpoints {
                self.preset_editor_closed(endpoint.handle)?;
            }
        } else {
            self.preset_editor_closed(endpoint.handle)?;
        }
        let generation = binding.generation;
        self.wait_for_manual_preset_audio(endpoint)
            .map_err(Error::Selection)
            .map_err(ApplyError::Candidate)?;
        self.drain_preset_receipts(engine)?;
        let composition = self
            .plugin_state_capture
            .as_ref()
            .ok_or(ApplyError::SelectionChanged)?;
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
        let bytes = state.read_verified(store).map_err(ApplyError::Blob)?;
        let witness = if lifecycle == LifecycleState::Processing {
            let witness =
                self.capture_processing_witness(engine, generation, endpoint, provenance, cancel)?;
            if witness.bytes != bytes {
                return Err(ApplyError::OldStateChanged);
            }
            witness
        } else {
            if !engine.stopped_at_origin() {
                return Err(ApplyError::UnsupportedBoundary);
            }
            let ParameterEnumerationStatus::Current(parameters) = composition
                .preset_target_parameters(generation, endpoint)
                .map_err(|error| ApplyError::Candidate(Error::Host(error)))?
            else {
                return Err(ApplyError::OldStateChanged);
            };
            OldWitness {
                host: composition.preset_host(),
                owner: StoppedPresetOwner {
                    endpoint,
                    cursor: 0,
                },
                lifecycle,
                provenance,
                parameters,
                bytes,
                capture: None,
            }
        };
        witness
            .unchanged()
            .map_err(|_| ApplyError::OldStateChanged)?;
        Ok((generation, witness))
    }
}

#[cfg(test)]
mod watermark_tests {
    use super::settled_host_watermark;
    use ruviform_plugin_host::QuiescedCaptureWatermark;

    #[test]
    fn capture_watermark_requires_complete_actual_calls_and_no_loss() {
        let mut actual = QuiescedCaptureWatermark::default();
        actual.calls = 3;
        actual.submitted = 3;
        actual.settled = 3;
        actual.child_completed = 3;
        actual.last_submitted = Some(3);
        actual.last_child_completed = Some(3);
        assert!(settled_host_watermark(3, actual));
        assert!(!settled_host_watermark(2, actual));
        actual.capture_denials = 1;
        assert!(!settled_host_watermark(3, actual));
        actual.capture_denials = 0;
        actual.last_child_completed = Some(2);
        assert!(!settled_host_watermark(3, actual));
        actual.last_child_completed = Some(3);
        actual.child_completed = 2;
        actual.child_rejected = 1;
        assert!(!settled_host_watermark(3, actual));
    }
}

//! Explicit held export from the same authenticated manual stopped
//! Processing owner already supported by preset adoption. The only
//! post-capture host operation is revalidation of the same opaque proof.

use std::{ffi::OsStr, rc::Rc, sync::atomic::AtomicBool};

use ruviform_io_file::PublishParent;
use ruviform_plugin_vst3::preset::PresetLayout;
use synvelis_project::{
    PluginRef, controller::ProjectBaselineIdentity, preset_state::Vst3PresetStateTarget,
};

use super::{ApplyError, OldWitness, check_provenance, preset_layout, settled_host_watermark};
use crate::{
    SynvelisApp,
    engine::SessionRoutingEngine,
    plugin_registry::PluginRegistryEntry,
    vstpreset::{
        VerifiedPresetTarget, Vst3PresetExportError as E, Vst3PresetExportReceipt,
        Vst3PresetPreviewError, exact_target, publish_verified_preset_state, sha256_hex,
    },
};

impl SynvelisApp {
    // Export's shared-reference API must not silently consume the regular
    // App-owned observation drains. Require their honest current reports
    // in addition to the independent physical-call ledger checked below.
    fn stopped_export_observations_ready(&self, generation: u64) -> bool {
        let report = &self.ui.last_control_drain;
        report.attached
            && report.generation == generation
            && !report.generation_gated
            && !report.inactive_gated
            && report.drained == 1
            && report.failed == 0
            && report.unavailable == 0
            && report.unrouted == 0
            && report.errors.is_empty()
            && self
                .ui
                .last_control_notice_drain
                .as_ref()
                .is_some_and(|notice| {
                    notice.attached
                        && notice.generation == generation
                        && !notice.generation_gated
                        && !notice.inactive_gated
                        && notice.drained == 1
                        && notice.failed == 0
                        && notice.unavailable == 0
                        && notice.unrouted == 0
                        && notice.errors.is_empty()
                        && notice.authority_changed.is_empty()
                })
    }

    // The selected graph and Project belong to one manual owner. Do not
    // call bind_vst3_preset_target here: an ordinary host target command
    // after capture would invalidate the very proof this export requires.
    fn stopped_export_still_current(
        &self,
        engine: &SessionRoutingEngine,
        owner: &ProjectBaselineIdentity,
        target: &VerifiedPresetTarget,
        old: &OldWitness,
    ) -> bool {
        let session = self.workspace.session();
        let generation = target.binding.graph_generation;
        if self.manual_preset_boundary().is_err()
            || self.preset_editor_closed(target.handle).is_err()
            || session.revision() != target.base_revision
            || &session.controller().baseline_identity() != owner
            || engine.plugin_state_handles(generation).len() != 1
            || !self.stopped_export_observations_ready(generation)
            || !session
                .project()
                .plugin_instances
                .instances
                .get(&target.processor)
                .is_some_and(|identity| {
                    identity.id == target.instance_id
                        && identity.plugin.descriptor == target.binding.descriptor
                        && identity.plugin.version == target.binding.version
                        && identity.plugin.capability_revision == target.binding.capability_revision
                })
            || !self
                .plugin_state_capture
                .as_ref()
                .is_some_and(|composition| Rc::ptr_eq(&composition.preset_host(), &old.host))
        {
            return false;
        }
        let Some(capture) = old.capture.as_ref() else {
            return false;
        };
        engine
            .quiescent_preset_capture_evidence(
                session.project(),
                session.revision(),
                owner,
                generation,
                target.processor,
                target.handle,
            )
            .is_ok_and(|control| {
                control.endpoint == capture.proof().endpoint()
                    && settled_host_watermark(control.physical_calls, capture.proof().watermark())
            })
            && old.unchanged().is_ok()
    }

    pub(in crate::vstpreset) fn export_processing_vst3_preset(
        &self,
        target: &VerifiedPresetTarget,
        registered: &PluginRegistryEntry,
        layout: PresetLayout,
        parent: &PublishParent,
        leaf: &OsStr,
    ) -> Result<Vst3PresetExportReceipt, E> {
        // Preserve the original public export signature. This opt-in
        // capture is the already-certified ordinary single-owner,
        // manual stopped origin, not a live/split rendering transaction.
        let engine = self.manual_preset_boundary().map_err(|_| E::NotQuiescent)?;
        let generation = target.binding.graph_generation;
        if engine.plugin_state_handles(generation).len() != 1
            || !self.stopped_export_observations_ready(generation)
        {
            return Err(E::NotQuiescent);
        }
        self.preset_editor_closed(target.handle)
            .map_err(|_| E::NotQuiescent)?;
        let session = self.workspace.session();
        let owner = session.controller().baseline_identity();
        if session.revision() != target.base_revision {
            return Err(E::SelectionChanged);
        }
        let composition = self
            .plugin_state_capture
            .as_ref()
            .ok_or(E::SelectionChanged)?;

        // All ordinary host queries finish BEFORE the authenticated
        // capture. Prove the same actual registered artifact, component,
        // host mode and instance as the initial selection.
        let provenance = composition
            .preset_target_provenance(generation, target.endpoint())
            .map_err(|error| E::Selection(Vst3PresetPreviewError::Host(error)))?;
        let (digest, class, instance) =
            exact_target(registered, &provenance).map_err(E::Selection)?;
        if digest != target.artifact_digest
            || class != target.component_class_id
            || instance != &target.host_instance
        {
            return Err(E::SelectionChanged);
        }
        let authored = Vst3PresetStateTarget {
            project_id: session.project().project_id,
            processor: target.processor,
            instance: target.instance_id,
            plugin: PluginRef {
                descriptor: target.binding.descriptor.clone(),
                version: target.binding.version.clone(),
                capability_revision: target.binding.capability_revision,
            },
            artifact_digest: format!("sha256:{}", target.artifact_digest)
                .parse()
                .map_err(|_| E::SelectionChanged)?,
            class_id: class.0,
            layout: preset_layout(layout).map_err(|_| E::SelectionChanged)?,
        };
        check_provenance(&provenance, &authored).map_err(|_| E::SelectionChanged)?;

        let old = self
            .capture_processing_witness(
                &engine,
                generation,
                target.endpoint(),
                provenance,
                &AtomicBool::new(false),
            )
            .map_err(|error| match error {
                ApplyError::QuiescedCapture(error) => E::QuiescedCapture(error),
                ApplyError::SelectionChanged => E::SelectionChanged,
                _ => E::NotQuiescent,
            })?;
        let captured_state_digest = sha256_hex(&old.bytes);
        let (publication, file_digest) =
            publish_verified_preset_state(parent, leaf, &old.bytes, class, layout, || {
                self.stopped_export_still_current(&engine, &owner, target, &old)
            })?;
        Ok(Vst3PresetExportReceipt {
            instance_id: target.instance_id,
            base_revision: target.base_revision,
            captured_state_digest,
            file_digest,
            publication,
        })
    }
}

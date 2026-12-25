//! Same manual owner, finite two real independent tracks. No generic
//! rebuild or state capture of the retained non-target.
#[cfg(test)]
use super::merge_observed_cycles;
use super::{
    BTreeMap, PresetPublicationError, ProbeTraceBridge, ProcessorId, Project,
    ProjectBaselineIdentity, ProjectRevision, Rc, RefCell, RoutingActivationReceipt,
    RoutingBuildRequestId, RoutingCompileRequest, RoutingControlDispatch, SessionEngineError,
    SessionRoutingBackend, SessionRoutingEngine, compile_midi_clip_evidence, resolver,
};
use ruviform_plugin_host::{PluginHost, QuiescedStateCapture};

impl SessionRoutingEngine<ProbeTraceBridge> {
    #[expect(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        reason = "Prepare, checkpoint, reserve and commit exact same-owner target-only history with no side effects on rejection."
    )]
    pub(crate) fn publish_prepared_targeted_preset(
        &self,
        current: &Project,
        revision: ProjectRevision,
        owner: &ProjectBaselineIdentity,
        prior_generation: u64,
        processor: ProcessorId,
        candidate: &Project,
        next_revision: ProjectRevision,
        host: &Rc<RefCell<PluginHost>>,
        captured: &QuiescedStateCapture,
        precommit: impl FnOnce() -> Result<(), synvelis_project::Error>,
    ) -> Result<RoutingActivationReceipt, PresetPublicationError> {
        if !RoutingControlDispatch::supports_stopped_targeted_preset(current, processor) {
            return Err(PresetPublicationError::Boundary(
                "unsupported targeted preset shape",
            ));
        }
        let mut inner = self.inner.borrow_mut();
        let inner = &mut *inner;
        Self::check_preset_owner_boundary(
            inner,
            current,
            revision,
            owner,
            prior_generation,
            processor,
        )?;
        let previous = inner.bridge.plugin_state_handles(prior_generation);
        let media_root = inner.config.media_root.clone();
        let formats = current
            .sources
            .keys()
            .map(|source| {
                resolver::canonical_format(current, *source, &media_root)
                    .map(|format| (*source, format))
                    .map_err(|error| {
                        PresetPublicationError::Clip(SessionEngineError::ClipResolve {
                            source_id: *source,
                            error: error.to_string(),
                        })
                    })
            })
            .collect::<Result<BTreeMap<_, _>, _>>()?;
        if formats != inner.source_formats {
            return Err(PresetPublicationError::Boundary(
                "targeted source format pin changed",
            ));
        }
        let request = RoutingCompileRequest {
            request_id: RoutingBuildRequestId(inner.next_request_id),
            expected_project_revision: next_revision,
            mode: inner.config.mode,
            resource_budget: inner.config.budget,
            runtime_instance: inner.config.runtime_instance,
            device_clock_epoch: inner.config.device_clock_epoch,
        };
        inner.next_request_id =
            inner
                .next_request_id
                .checked_add(1)
                .ok_or(PresetPublicationError::Boundary(
                    "routing request identity exhausted",
                ))?;
        let catalog_before = inner
            .param_catalog
            .as_ref()
            .map(|cell| (Rc::clone(cell), cell.borrow().clone()));
        let checkpoint = inner
            .bridge
            .engine()
            .checkpoint_active_publication(prior_generation, request.request_id)
            .ok_or(PresetPublicationError::Boundary(
                "prior graph did not have verified active publication receipt",
            ))?;
        let dispatch = inner
            .dispatch
            .as_mut()
            .ok_or(PresetPublicationError::Boundary("no exact old dispatcher"))?;
        let publication = dispatch.publish_stopped_targeted_preset(
            inner.bridge.engine_mut(),
            &request,
            current,
            revision,
            candidate,
            processor,
            &media_root,
            host,
            captured,
            precommit,
        );
        let receipt = match publication {
            Ok(receipt) => receipt,
            Err(error) => {
                if let Some((cell, prior)) = catalog_before {
                    *cell.borrow_mut() = prior;
                }
                let error = PresetPublicationError::Routing(error);
                let dispatch_unchanged = inner.last_control_error.is_none()
                    && dispatch.is_quiescent_for_targeted_preset(prior_generation, processor);
                let actual = inner.bridge.plugin_state_handles(prior_generation);
                let unchanged = actual.len() == previous.len()
                    && actual
                        .iter()
                        .zip(&previous)
                        .all(|(a, b)| a.processor == b.processor && a.handle == b.handle);
                if !unchanged
                    || !dispatch_unchanged
                    || !inner.bridge.engine_mut().restore_active_publication(
                        checkpoint,
                        current,
                        revision,
                        inner.config.engine_config_generation,
                        inner.source_format_generation,
                    )
                {
                    return Err(PresetPublicationError::PriorAuthorityUnverified {
                        cause: Box::new(error),
                    });
                }
                return Err(error);
            }
        };
        inner.graph_builds += 1;
        inner.last_built_revision = next_revision;
        inner.published_baseline = Some((owner.clone(), next_revision));
        inner.last_prepare_error = None;
        inner.last_control_error = None;
        inner.midi_evidence = compile_midi_clip_evidence(candidate, &inner.config.engine);
        inner.smpte_evidence = crate::smpte_delivery::not_reconciled(candidate);
        inner.pending_observe_cycles.clear();
        inner.last_observed_window = None;
        // Control owner was already rebound in the reserved publication.
        // Do not call the generic sync/vend path or restage its retained
        // musical/transport plan.
        Ok(receipt)
    }

    // Manual actual fixture setup: unlike the legacy single-owner test
    // helper, the real seek drain is observed before testing an operation
    // that promises a retained node's physical cursor.
    #[cfg(test)]
    pub(crate) fn stop_manual_targeted_test_at_origin(&self) {
        let mut inner = self.inner.borrow_mut();
        let inner = &mut *inner;
        let mut dispatch = inner.dispatch.as_mut();
        let mut observed = Vec::new();
        let mut last = None;
        inner.bridge.engine_mut().seek_observed(0, &mut |window| {
            if let Some(dispatch) = dispatch.as_mut()
                && let Some(nodes) = dispatch.observe_block_frames(
                    window.generation,
                    window.call_start_frame,
                    window.call_frames,
                )
            {
                observed.push(merge_observed_cycles(nodes));
            }
            last = Some(window);
        });
        inner.bridge.engine_mut().stop();
        inner.pending_observe_cycles.append(&mut observed);
        if let Some(window) = last {
            inner.last_observed_window = Some(window);
        }
    }
}

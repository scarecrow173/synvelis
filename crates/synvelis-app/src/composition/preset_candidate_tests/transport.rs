//! Product transport stop without an explicit seek or a plugin lifecycle change.
use super::*;
use crate::vstpreset::Vst3PresetApplyError;
use synvelis_player::driver::DriverState;

#[path = "transport/gates.rs"]
mod gates;
#[path = "transport/split.rs"]
mod split;

fn wait_for(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ready() {
        assert!(Instant::now() < deadline, "fixture barrier did not settle");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn manual_stop_latches_the_current_frame_without_rendering_or_rebuilding() {
    let mut app = SynvelisApp::new(BackendReport::available("test", "transport".into()));
    compose_product_routing(&mut app, Some(synvelis_test_support::test_tmp_dir()));
    let session = app.workspace_mut().session_mut();
    session
        .apply(
            ProjectOp::SetProjectName {
                name: "stop".into(),
            },
            session.revision(),
        )
        .unwrap();
    let engine = app.routing_engine.clone().unwrap();
    app.transport_set(true);
    let step = engine.run(2, PumpPolicy::Every(1)).unwrap();
    let receipt = engine.receipt().unwrap();
    let lease = app.workspace().session().controller().revision_lease();
    let read = || engine.with_probe_bridge(|b| (b.engine().state(), b.engine().cursor()));
    assert!(step.frames > 0);
    assert_eq!(read(), (DriverState::Playing, step.frames));
    app.transport_set(false);
    assert_eq!(read(), (DriverState::Stopped, step.frames));
    assert!(lease.is_live());
    assert_eq!(engine.receipt(), Some(receipt));
}

struct ProjectFixture {
    app: SynvelisApp,
    entry: PluginRegistryEntry,
    processor: ProcessorId,
    selected: PluginInstanceId,
    layout: PresetLayout,
    file: Vec<u8>,
    root: PresetScratch,
}

fn gain_file(entry: &PluginRegistryEntry, layout: PresetLayout, gain: f64) -> Vec<u8> {
    let class = PresetClassId::from_native_descriptor_id(entry.descriptor.id).unwrap();
    encode_v1(&preset_blob(layout, gain), class, layout).unwrap()
}

impl ProjectFixture {
    fn new(label: &str, layout: PresetLayout) -> (Self, ProductRoutingReattachPolicy) {
        let (mut fixture, policy) = Self::with_processor(label, layout, add_pcm_track);
        add_gain_target(&mut fixture.app, fixture.processor, 0);
        (fixture, policy)
    }

    fn with_processor(
        label: &str,
        layout: PresetLayout,
        insert: impl FnOnce(
            &mut SynvelisApp,
            &std::path::Path,
            &PluginRegistryEntry,
        ) -> (ProcessorId, PluginInstanceId),
    ) -> (Self, ProductRoutingReattachPolicy) {
        let (entry, policy) = registered_policy(match layout {
            PresetLayout::Single => "test_stateful_single",
            PresetLayout::Distributed => "test_stateful",
            _ => unreachable!(),
        });
        let root = PresetScratch(
            synvelis_test_support::test_tmp_dir()
                .join(format!("sv1461-{label}-{layout:?}-{}", std::process::id())),
        );
        std::fs::create_dir(&root.0).unwrap();
        let mut app = SynvelisApp::new(BackendReport::available("test", "sv1461".to_owned()));
        app.project_new(root.0.join("project").to_str().unwrap(), Some("transport"))
            .unwrap();
        let (processor, selected) = insert(&mut app, &root.0, &entry);
        let file = gain_file(&entry, layout, 0.5);
        (
            Self {
                app,
                entry,
                processor,
                selected,
                layout,
                file,
                root,
            },
            policy,
        )
    }

    fn manual(label: &str, layout: PresetLayout) -> Self {
        let (mut fixture, policy) = Self::new(label, layout);
        compose_product_routing_with_policy(
            &mut fixture.app,
            Some(fixture.root.0.join("project")),
            policy,
        )
        .unwrap();
        fixture
    }

    fn select(&self) -> Vst3PresetPreview {
        self.app
            .inspect_selected_vst3_preset(
                self.selected,
                &self.entry,
                self.layout,
                self.file.as_slice(),
            )
            .unwrap()
    }

    fn apply(
        &mut self,
        preview: &Vst3PresetPreview,
    ) -> Result<crate::vstpreset::Vst3PresetApplyReceipt, Vst3PresetApplyError> {
        self.app.apply_selected_vst3_preset(
            self.selected,
            &self.entry,
            preview,
            self.file.as_slice(),
        )
    }

    fn stop_from_workspace(&mut self) {
        let stop = synvelis_workspace::CommandContext {
            id: "transport.stop".into(),
            origin_window: None,
            origin_view: None,
            input: synvelis_workspace::InputContext::View,
            explicit_targets: Vec::new(),
            selection: None,
            expected_revision: None,
            arg: None,
        };
        assert!(matches!(
            self.app.workspace_mut().dispatch(stop),
            synvelis_workspace::CommandOutcome::Applied { revision: None }
        ));
    }

    fn assert_stopped(&self, frame: usize) {
        assert!(!self.app.workspace().session().transport().playing);
        self.app
            .routing_engine
            .as_ref()
            .unwrap()
            .with_probe_bridge(|bridge| {
                assert_eq!(bridge.engine().state(), DriverState::Stopped);
                assert_eq!(bridge.engine().cursor(), frame as u64);
            });
    }

    fn play(&mut self) -> PluginHandle {
        self.app.transport_set(true);
        drive_new_generation_pcm(&self.app, self.processor, 1.0)
    }

    fn assert_capture_owner(&self, cursor: usize) {
        use synvelis_project::{CounterIdGenerator, ProjectController};
        let engine = self.app.routing_engine.as_ref().unwrap();
        let session = self.app.workspace().session();
        let (generation, endpoint) = active_preset_endpoint(&self.app, self.processor);
        let baseline = session.controller().baseline_identity();
        let foreign = ProjectController::new(
            session.project().clone(),
            Box::new(CounterIdGenerator::new(1)),
        )
        .baseline_identity();
        let evidence = |owner, generation| {
            engine.quiescent_preset_capture_evidence(
                session.project(),
                session.revision(),
                owner,
                generation,
                self.processor,
                endpoint.handle,
            )
        };
        assert!(evidence(&foreign, generation).is_err());
        assert!(evidence(&baseline, generation + 1).is_err());
        let (owner, control) = evidence(&baseline, generation).unwrap();
        assert_eq!(owner.cursor, cursor as u64);
        assert_eq!(owner.endpoint.handle, endpoint.handle);
        assert!(control.window_confirmed);
        assert_eq!(control.observed_calls, 4);
        assert_eq!(control.latency_warmup_calls, PRESET_LOOKAHEAD as u64);
    }

    fn send_gain(&self, position: usize, value: f64) {
        let engine = self.app.routing_engine.as_ref().unwrap();
        let session = self.app.workspace().session();
        let write = synvelis_player::FastControlWrite {
            target: session
                .project()
                .control
                .targets
                .values()
                .find(|target| {
                    target.owner == synvelis_project::ControlOwner::Processor(self.processor)
                })
                .unwrap()
                .id,
            value,
            means: ruviform_plugin_core::ParamWriteMeans::TimedEvent,
            position: ruviform_media_core::MediaTime::new(
                i64::try_from(position).unwrap(),
                engine.control_frame_base().unwrap(),
            ),
            project_revision: session.revision(),
            transport_generation: None,
        };
        assert_eq!(
            engine.control_fast_control(session.project(), write),
            Some(synvelis_player::FastControlOutcome::Delivered)
        );
    }

    fn expect_retained(&mut self, cursor: usize, reject: impl FnOnce(&mut Self)) {
        self.expect_retained_at(cursor, 0, 1.0, reject);
    }

    fn expect_retained_at(
        &mut self,
        cursor: usize,
        start: usize,
        gain: f32,
        reject: impl FnOnce(&mut Self),
    ) {
        let engine = self.app.routing_engine.clone().unwrap();
        let (generation, endpoint) = active_preset_endpoint(&self.app, self.processor);
        let token = engine
            .control_endpoint_detach_token(self.processor)
            .unwrap();
        let graph = engine.receipt().unwrap();
        let session = self.app.workspace().session();
        let project = session.project().clone();
        let history: Vec<_> = session.controller().history_states().cloned().collect();
        let lease = session.controller().revision_lease();
        let revision = session.revision();
        self.assert_stopped(cursor);
        reject(self);

        let session = self.app.workspace().session();
        assert!(lease.is_live());
        assert_eq!(session.project(), &project);
        assert_eq!(session.revision(), revision);
        assert!(session.controller().history_states().eq(&history));
        assert_eq!(engine.receipt(), Some(graph));
        assert_eq!(
            engine.control_endpoint_detach_token(self.processor),
            Some(token)
        );
        self.assert_stopped(cursor);
        let capture = self.app.plugin_state_capture.as_ref().unwrap();
        let host = capture.preset_host();
        let handle = endpoint.handle;
        settle_before_readback(&host.borrow(), handle);
        assert_eq!(
            host.borrow().lifecycle_state(handle),
            Some(LifecycleState::Processing)
        );
        assert!(matches!(
            capture
                .preset_target_parameters(generation, endpoint)
                .unwrap(),
            ruviform_plugin_core::ParameterEnumerationStatus::Current(_)
        ));
        let state = host
            .borrow_mut()
            .execute(HostCommand::SaveState { handle })
            .unwrap();
        let HostReply::State { bytes } = state else {
            panic!("live readback failed")
        };
        assert_eq!(bytes, preset_blob(self.layout, f64::from(gain)));
        assert_control_bindings(&self.app, 1);
        self.app.transport_set(true);
        // No seek, reset, or extra warmup: both in-pipeline blocks must
        // still arrive at their original sample positions.
        assert_preset_pcm(
            &render_preset_blocks(&self.app),
            PRESET_SPAN,
            start,
            cursor,
            gain,
        );
        assert_eq!(
            active_preset_endpoint(&self.app, self.processor).1.handle,
            handle
        );
    }
}

fn product_stop_transaction(layout: PresetLayout) {
    let mut f = ProjectFixture::manual("transaction", layout);
    let processor = f.processor;
    let old = f.play();
    let preview = f.select();
    assert!(matches!(
        f.apply(&preview),
        Err(Vst3PresetApplyError::UnsupportedBoundary)
    ));
    f.app.transport_set(false);
    let session = f.app.workspace().session();
    let revision = session.revision();
    let history = session.controller().history_states().count();
    let before = preset_blob(layout, 1.0);
    let after = preset_blob(layout, 0.5);
    let host = f.app.plugin_state_capture.as_ref().unwrap().preset_host();
    let receipt = f
        .apply(&preview)
        .expect("ordinary product stop must admit the settled owner");
    assert_eq!(receipt.previous_digest, ContentDigest::sha256(&before));
    assert_eq!(receipt.adopted_digest, ContentDigest::sha256(&after));
    assert_eq!(receipt.revision, ProjectRevision(revision.0 + 1));
    assert_eq!(
        f.app
            .workspace()
            .session()
            .controller()
            .history_states()
            .count(),
        history + 1
    );
    assert_eq!(saved_ref_digest(&f.app, processor), receipt.adopted_digest);
    f.assert_stopped(PRESET_SPAN);

    // A second operation before the first callback must leave the pending
    // graph intact, including the old, still Processing attachment.
    let engine = f.app.routing_engine.clone().unwrap();
    let pending = f.app.workspace().session().project().clone();
    let lease = f.app.workspace().session().controller().revision_lease();
    assert!(f.app.op_project_undo().is_err());
    assert!(lease.is_live());
    assert_eq!(f.app.workspace().session().project(), &pending);
    assert_eq!(engine.receipt(), Some(receipt.graph.clone()));
    assert_eq!(
        host.borrow().lifecycle_state(old),
        Some(LifecycleState::Processing)
    );
    assert!(matches!(
        host.borrow_mut().execute(HostCommand::SaveState { handle: old }),
        Ok(HostReply::State { bytes }) if bytes == before
    ));
    f.assert_stopped(PRESET_SPAN);
    f.app.transport_set(true);
    let applied = check_adoption(&f.app, processor, Some(old), 1, &after, 0.5, PRESET_SPAN);
    f.stop_from_workspace();
    f.assert_stopped(PRESET_SPAN * 2);
    f.app.op_project_undo().unwrap();
    assert_eq!(saved_ref_digest(&f.app, processor), receipt.previous_digest);
    assert_eq!(
        f.app.workspace().session().revision(),
        ProjectRevision(revision.0 + 2)
    );
    f.assert_stopped(PRESET_SPAN * 2);
    f.app.transport_set(true);
    let restored = check_adoption(
        &f.app,
        processor,
        Some(applied),
        1,
        &before,
        1.0,
        PRESET_SPAN * 2,
    );
    f.app.transport_set(false);
    f.app.op_project_redo().unwrap();
    assert_eq!(saved_ref_digest(&f.app, processor), receipt.adopted_digest);
    assert_eq!(
        f.app.workspace().session().revision(),
        ProjectRevision(revision.0 + 3)
    );
    f.assert_stopped(PRESET_SPAN * 3);
    f.app.transport_set(true);
    check_adoption(
        &f.app,
        processor,
        Some(restored),
        1,
        &after,
        0.5,
        PRESET_SPAN * 3,
    );
    f.app.transport_set(false);
    f.app.project_save().unwrap();
    drop(host);
    f.app
        .project_open(f.root.0.join("project").to_str().unwrap())
        .unwrap();
    assert_eq!(saved_ref_digest(&f.app, processor), receipt.adopted_digest);
    check_adoption(&f.app, processor, None, 1, &after, 0.5, 0);
}

#[test]
#[ignore = "requires current-lock real VST3 runner and stateful_single"]
fn real_product_stop_single_preserves_cursor_across_apply_undo_redo() {
    product_stop_transaction(PresetLayout::Single);
}

#[test]
#[ignore = "requires current-lock real VST3 runner and stateful"]
fn real_product_stop_distributed_preserves_cursor_across_apply_undo_redo() {
    product_stop_transaction(PresetLayout::Distributed);
}

fn assert_saved_preset_blob(app: &SynvelisApp, expected: ContentDigest) {
    use synvelis_project::{
        controller::history_provenance::ManifestCorrelation,
        plugin_state::{PluginStateOutcome, PluginStateStore, parse_plugin_state_manifest},
    };
    let store = app.store.as_ref().unwrap().plugin_state_store().unwrap();
    let correlation = app
        .workspace()
        .session()
        .live_content_provenance()
        .manifest_correlation();
    let ManifestCorrelation::Selected {
        manifest_name,
        manifest_digest,
    } = correlation
    else {
        panic!("expected a unique saved manifest: {correlation:?}");
    };
    let bytes = store.read_manifest(manifest_name).unwrap();
    assert_eq!(ContentDigest::sha256(&bytes), *manifest_digest);
    let manifest = parse_plugin_state_manifest(&bytes).unwrap();
    assert!(
        matches!(manifest.entries[0].outcome, PluginStateOutcome::Captured {
        blob_digest, ..
    } if blob_digest == expected),
        "{manifest:?}"
    );
}

#[test]
#[ignore = "requires current-lock real VST3 runner and stateful_single"]
fn real_preset_history_cannot_discard_a_different_correlated_save() {
    use synvelis_project::controller::PresetHistoryDirection;
    let mut f = ProjectFixture::manual("save", PresetLayout::Single);
    let old = f.play();
    f.app.transport_set(false);
    let preview = f.select();
    let receipt = f.apply(&preview).unwrap();
    f.app.transport_set(true);
    let selected_handle = check_adoption(
        &f.app,
        f.processor,
        Some(old),
        1,
        &preset_blob(f.layout, 0.5),
        0.5,
        PRESET_SPAN,
    );
    let host = f.app.plugin_state_capture.as_ref().unwrap().preset_host();
    let store = f.app.store.as_ref().unwrap().plugin_state_store().unwrap();
    assert!(
        f.app
            .workspace()
            .session()
            .controller()
            .prepare_preset_history_step(PresetHistoryDirection::Undo, &store)
            .unwrap()
            .is_some()
    );
    // A live parameter change is captured by Save, but does not edit
    // the immutable authored state reference.
    f.send_gain(0, 0.5);
    let _ = render_preset_blocks(&f.app);
    f.app.transport_set(false);
    // Save immediately, with no test-side wait for the final audio reply.
    f.app.project_save().unwrap();
    let audio = host.borrow().audio_counters(selected_handle).unwrap();
    assert_eq!(audio.submitted_blocks, audio.completed_blocks);
    assert_eq!(audio.child_rejected_completions, 0);
    assert_saved_preset_blob(&f.app, receipt.previous_digest);
    assert_eq!(
        saved_ref_digest(&f.app, f.processor),
        receipt.adopted_digest
    );
    // Even if the transient live value returns to the authored value,
    // a prepared Undo must not silently discard the conflicting Save.
    f.send_gain(PRESET_SPAN, 0.25);
    f.app.transport_set(true);
    let _ = render_preset_blocks(&f.app);
    f.app.transport_set(false);
    f.expect_retained_at(4 * PRESET_SPAN, PRESET_SPAN, 0.5, |f| {
        assert!(
            f.app
                .workspace()
                .session()
                .controller()
                .prepare_preset_history_step(PresetHistoryDirection::Undo, &store)
                .is_err(),
            "the same history edge now conflicts with its correlated manifest"
        );
        let result = f.app.adopt_preset_history(PresetHistoryDirection::Undo);
        assert!(
            matches!(result, Err(Vst3PresetApplyError::Domain(_))),
            "{result:?}"
        );
    });
}

#[test]
#[ignore = "requires current-lock real VST3 runner and stateful"]
fn real_product_stop_rejects_stale_selection_partial_restore_and_full_command_batch() {
    let mut f = ProjectFixture::manual("rollback", PresetLayout::Distributed);
    f.play();
    f.app.transport_set(false);
    let preview = f.select();
    f.expect_retained(PRESET_SPAN, |f| {
        let mut wrong_owner = preview.clone();
        wrong_owner.host_instance.token.push_str("-retired");
        let mut wrong_generation = preview.clone();
        wrong_generation.binding.graph_generation += 1;
        for stale in [wrong_owner, wrong_generation] {
            assert!(matches!(
                f.apply(&stale),
                Err(Vst3PresetApplyError::SelectionChanged)
            ));
        }
        // The component is valid; only the controller checksum is damaged.
        let mut partial = preset_blob(f.layout, 0.5);
        *partial.last_mut().unwrap() ^= 1;
        let file = encode_v1(&partial, preview.component_class_id, f.layout).unwrap();
        let selected = f
            .app
            .inspect_selected_vst3_preset(f.selected, &f.entry, f.layout, file.as_slice())
            .unwrap();
        let result =
            f.app
                .apply_selected_vst3_preset(f.selected, &f.entry, &selected, file.as_slice());
        assert!(
            matches!(
                result,
                Err(Vst3PresetApplyError::Candidate(
                    Vst3PresetCandidateError::Host(HostError::PluginFailed)
                ))
            ),
            "{result:?}"
        );
    });
    f.app.transport_set(false);
    f.expect_retained(2 * PRESET_SPAN, |f| {
        f.app
            .routing_engine
            .as_ref()
            .unwrap()
            .with_control_dispatch(
                synvelis_player::RoutingControlDispatch::oversize_next_preset_for_test,
            )
            .unwrap();
        let result = f.apply(&preview);
        assert!(
            matches!(&result, Err(Vst3PresetApplyError::Publication(error))
            if error.contains("CommandChannelFull") && !error.contains("PriorAuthorityUnverified")),
            "{result:?}"
        );
    });
}

#[test]
#[ignore = "requires current-lock real VST3 runner and stateful_single"]
fn real_product_stop_requires_fresh_drains_and_refuses_unacknowledged_dispatch() {
    let mut f = ProjectFixture::manual("dispatch", PresetLayout::Single);
    let current = f.play();
    f.app.transport_set(false);
    let preview = f.select();
    f.expect_retained(PRESET_SPAN, |f| {
        let session = f.app.workspace_mut().session_mut();
        session.control_with(synvelis_workspace::ControlSession::transport_play);
        session.control_mut().transport_pause();
        session.set_playing(false);
        assert!(matches!(
            f.apply(&preview),
            Err(Vst3PresetApplyError::UnsupportedBoundary)
        ));
        f.app
            .workspace_mut()
            .session_mut()
            .control_with(synvelis_workspace::ControlSession::transport_stop);
        f.app.drain_control_param_notices();
        f.app.drain_control_reports();
        assert_eq!(f.app.last_control_drain().drained, 1);
        f.assert_capture_owner(PRESET_SPAN);
        let drain = f.app.control_report_drain.take().unwrap();
        let result = f.apply(&preview);
        assert!(
            matches!(result, Err(Vst3PresetApplyError::UnsupportedBoundary)),
            "{result:?}"
        );
        // The same slot and generation can exist in two independent hosts.
        let mut foreign = ProjectFixture::manual("foreign", PresetLayout::Single);
        assert_eq!(foreign.play(), current);
        foreign.app.transport_set(false);
        f.app
            .set_control_report_drain(foreign.app.control_report_drain.take().unwrap());
        let result = f.apply(&preview);
        f.app.set_control_report_drain(drain);
        assert!(
            matches!(result, Err(Vst3PresetApplyError::UnsupportedBoundary)),
            "{result:?}"
        );
    });
    f.app.transport_set(false);
    f.expect_retained(2 * PRESET_SPAN, |f| {
        f.send_gain(0, 0.5);
        let result = f.apply(&preview);
        assert!(
            matches!(result, Err(Vst3PresetApplyError::UnsupportedBoundary)),
            "{result:?}"
        );
    });
}

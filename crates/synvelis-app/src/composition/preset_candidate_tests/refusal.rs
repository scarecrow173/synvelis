//! Failed Apply and Undo must keep the exact stopped owner playable.
use super::*;
use crate::vstpreset::{MAX_VSTPRESET_BYTES, Vst3PresetApplyError};
use synvelis_project::{
    controller::PresetHistoryDirection::Undo,
    preset_state::{
        PluginPresetStateRef, PreparedPresetStateChange, Vst3PresetStateLayout,
        Vst3PresetStateTarget,
    },
};

pub(super) fn check_retired_preview(
    app: &mut SynvelisApp,
    entry: &PluginRegistryEntry,
    retired: &Vst3PresetPreview,
    file: &[u8],
) {
    let selected = retired.instance_id;
    let fresh = app
        .inspect_selected_vst3_preset(selected, entry, retired.proposed_layout, file)
        .unwrap();
    assert_ne!(fresh.base_revision, retired.base_revision);
    assert_ne!(
        fresh.binding.graph_generation,
        retired.binding.graph_generation
    );
    let lease = app.workspace().session().controller().revision_lease();
    // Undo restored the state and stable instance but replaced the attachment.
    // Keep each other pin fresh to isolate a single disagreement.
    let mut old_generation = fresh.clone();
    old_generation.binding.graph_generation = retired.binding.graph_generation;
    let mut unidentified = fresh.clone();
    unidentified.host_instance.token.clear();
    for stale in [
        old_generation,
        unidentified,
        Vst3PresetPreview {
            base_revision: retired.base_revision,
            ..fresh.clone()
        },
        Vst3PresetPreview {
            component_class_id: PresetClassId([0xcc; 16]),
            ..fresh.clone()
        },
        Vst3PresetPreview {
            artifact_digest: "0".repeat(64),
            ..fresh.clone()
        },
    ] {
        assert!(matches!(
            app.apply_selected_vst3_preset(selected, entry, &stale, file),
            Err(Vst3PresetApplyError::SelectionChanged)
        ));
    }
    if fresh.proposed_layout == PresetLayout::Distributed {
        let wrong = Vst3PresetPreview {
            proposed_layout: PresetLayout::Single,
            ..fresh
        };
        assert!(matches!(
            app.apply_selected_vst3_preset(selected, entry, &wrong, file),
            Err(Vst3PresetApplyError::Candidate(
                Vst3PresetCandidateError::Selection(Vst3PresetPreviewError::Decode(
                    ruviform_plugin_vst3::preset::PresetError::LayoutMismatch
                ))
            ))
        ));
    }
    assert!(lease.is_live());
}

fn assert_unchanged_after_refusal(
    app: &mut SynvelisApp,
    processor: ProcessorId,
    layout: PresetLayout,
    reject: impl FnOnce(&mut SynvelisApp),
) {
    let old = drive_new_generation_pcm(app, processor, 1.0);
    stop_at_origin(app);
    let engine = app.routing_engine.clone().unwrap();
    let receipt = engine.receipt().unwrap();
    let endpoint = engine.control_endpoint_detach_token(processor).unwrap();
    let unbound = engine.control_report().unwrap().unbound;
    let session = app.workspace().session();
    let original = session.project().clone();
    let revision = session.revision();
    let lease = session.controller().revision_lease();
    let history: Vec<_> = session.controller().history_states().cloned().collect();

    reject(app);
    let session = app.workspace().session();
    assert_eq!(session.project(), &original);
    assert_eq!(session.revision(), revision);
    assert!(lease.is_live());
    assert!(session.controller().history_states().eq(&history));
    assert_eq!(engine.receipt().unwrap(), receipt);
    assert_eq!(
        engine.control_endpoint_detach_token(processor),
        Some(endpoint)
    );
    assert_eq!(engine.control_report().unwrap().unbound, unbound);
    assert_eq!(active_preset_endpoint(app, processor).1.handle, old);
    let host = app.plugin_state_capture.as_ref().unwrap().preset_host();
    assert_eq!(
        host.borrow().lifecycle_state(old),
        Some(LifecycleState::Processing)
    );
    assert!(matches!(
        host.borrow_mut().execute(HostCommand::SaveState { handle: old }),
        Ok(HostReply::State { bytes }) if bytes == preset_blob(layout, 1.0)
    ));
    // seek processes one block while draining the source. The two-block
    // pipeline still owes the last pre-seek block and that silent drain.
    for (channel, plane) in render_preset_blocks(app).iter().enumerate() {
        assert_eq!(plane.len(), (PRESET_LOOKAHEAD + 4) * PRESET_BLOCK);
        let lookahead = PRESET_LOOKAHEAD * PRESET_BLOCK;
        for (frame, sample) in plane.iter().enumerate() {
            let expected = if frame < lookahead - PRESET_BLOCK {
                let source = plane.len() + PRESET_BLOCK - lookahead + frame;
                synvelis_player::fixture::fixture_sample_f32(channel, source)
            } else if frame < lookahead {
                0.0
            } else {
                synvelis_player::fixture::fixture_sample_f32(channel, frame - lookahead)
            };
            assert_eq!(
                sample.to_bits(),
                expected.to_bits(),
                "ch {channel} frame {frame}"
            );
        }
    }
    assert_eq!(active_preset_endpoint(app, processor).1.handle, old);
}

#[test]
#[ignore = "requires actual same-lock VST3 generic L1 runner and stateful_single"]
fn real_unbound_preset_target_refuses_before_history_and_preserves_processing_pcm() {
    let (entry, policy) = registered_policy("test_stateful_single");
    let scratch = synvelis_test_support::test_tmp_dir()
        .join(format!("sv1440-unbound-{}", std::process::id()));
    std::fs::create_dir(&scratch).unwrap();
    let _remove = PresetScratch(scratch.clone());
    let bundle = scratch.join("project");
    let mut app = SynvelisApp::new(BackendReport::available("test", "sv1440".to_owned()));
    app.project_new(bundle.to_str().unwrap(), Some("unbound preset"))
        .unwrap();
    let (processor, selected) = add_pcm_track(&mut app, &scratch, &entry);
    // A valid Project contract whose parameter no longer exists in this binary.
    add_gain_target(&mut app, processor, 999);
    compose_product_routing_with_policy(&mut app, Some(bundle), policy).unwrap();
    assert_eq!(
        app.routing_engine
            .as_ref()
            .unwrap()
            .control_report()
            .unwrap()
            .unbound
            .len(),
        1
    );
    assert_unchanged_after_refusal(&mut app, processor, PresetLayout::Single, |app| {
        let layout = PresetLayout::Single;
        let class = PresetClassId::from_native_descriptor_id(entry.descriptor.id).unwrap();
        let file = encode_v1(&preset_blob(layout, 0.5), class, layout).unwrap();
        let preview = app
            .inspect_selected_vst3_preset(selected, &entry, layout, file.as_slice())
            .unwrap();
        let oversized = std::io::Read::take(
            std::io::repeat(0),
            u64::try_from(MAX_VSTPRESET_BYTES).unwrap() + 1,
        );
        assert!(matches!(
            app.apply_selected_vst3_preset(selected, &entry, &preview, oversized),
            Err(Vst3PresetApplyError::Candidate(
                Vst3PresetCandidateError::Selection(Vst3PresetPreviewError::TooLarge)
            ))
        ));
        let result = app.apply_selected_vst3_preset(selected, &entry, &preview, file.as_slice());
        assert!(
            matches!(&result, Err(Vst3PresetApplyError::Publication(error)) if error.contains("PluginCapabilityChanged")),
            "{result:?}"
        );
    });
}

#[test]
#[ignore = "requires actual same-lock VST3 generic L1 runner and distributed stateful"]
fn real_undo_rejects_damaged_cas_and_invalid_controller_state_without_replacing_live_audio() {
    let (entry, policy) = registered_policy("test_stateful");
    let scratch =
        synvelis_test_support::test_tmp_dir().join(format!("sv1440-undo-{}", std::process::id()));
    std::fs::create_dir(&scratch).unwrap();
    let _remove = PresetScratch(scratch.clone());
    let bundle = scratch.join("project");
    let mut app = SynvelisApp::new(BackendReport::available("test", "sv1440".to_owned()));
    app.project_new(bundle.to_str().unwrap(), Some("undo refusal"))
        .unwrap();
    let (processor, instance) = add_pcm_track(&mut app, &scratch, &entry);
    add_gain_target(&mut app, processor, 0);
    let layout = PresetLayout::Distributed;
    let class = PresetClassId::from_native_descriptor_id(entry.descriptor.id).unwrap();
    let (_, artifact) = artifact_receipt("SYNVELIS_PRESET_VST3_ARTIFACT");
    let mut store = app.store.as_ref().unwrap().plugin_state_store().unwrap();
    let controller = app.workspace_mut().session_mut().controller_mut();
    let target = Vst3PresetStateTarget {
        project_id: controller.live().project_id,
        processor,
        instance,
        plugin: controller.live().plugin_instances.instances[&processor]
            .plugin
            .clone(),
        artifact_digest: format!("sha256:{}", artifact.as_str()).parse().unwrap(),
        class_id: class.0,
        layout: Vst3PresetStateLayout::Distributed,
    };
    // Seed an adversarial history before connecting the engine. The ABI
    // applies the valid component before reading the damaged controller.
    // The Project and its CAS can validate the envelope, not the private RFST.
    let mut prior = preset_blob(layout, 0.5);
    *prior.last_mut().unwrap() ^= 1;
    let file = encode_v1(&prior, class, layout).unwrap();
    let previous = PluginPresetStateRef::stage(&mut store, target.clone(), &prior).unwrap();
    let valid = PluginPresetStateRef::stage(&mut store, target, &preset_blob(layout, 1.0)).unwrap();
    let prepared = PreparedPresetStateChange::prepare(
        controller,
        controller.live_revision(),
        previous.clone(),
        valid,
        &store,
    )
    .unwrap();
    controller
        .commit_prepared_preset_state(prepared, &store)
        .unwrap();
    let path = bundle.join("plugin-state/blobs").join(
        previous
            .digest()
            .to_string()
            .strip_prefix("sha256:")
            .unwrap(),
    );
    compose_product_routing_with_policy(&mut app, Some(bundle), policy).unwrap();

    assert_unchanged_after_refusal(&mut app, processor, layout, |app| {
        // A damaged history blob must fail at domain verification, before
        // any attach. Repair only the test's private CAS fixture.
        std::fs::write(&path, b"bad").unwrap();
        let error = app.op_project_undo().unwrap_err();
        assert!(error.message.contains("Domain("), "{error:?}");
        std::fs::write(&path, &prior).unwrap();
        assert_eq!(previous.read_verified(&store).unwrap(), prior);
        let preview = app
            .inspect_selected_vst3_preset(instance, &entry, layout, file.as_slice())
            .unwrap();
        assert_eq!(preview.decoded_state_digest, sha256_hex(&prior));
        let error = app.op_project_undo().unwrap_err();
        assert!(error.message.contains("PluginUnavailable"), "{error:?}");
        // The same bytes also reach the isolated ABI through Apply.
        let result = app.apply_selected_vst3_preset(instance, &entry, &preview, file.as_slice());
        assert!(
            matches!(
                result,
                Err(Vst3PresetApplyError::Candidate(
                    Vst3PresetCandidateError::Host(HostError::PluginFailed)
                ))
            ),
            "{result:?}"
        );
        assert!(
            app.workspace()
                .session()
                .controller()
                .preset_history_pending(Undo)
        );
    });
}

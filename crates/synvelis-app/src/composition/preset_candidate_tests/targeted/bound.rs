//! Actual existing manual control path on the retained same VST3 attachment.
use super::*;
use ruviform_media_core::{MediaTime, TimeBase};
use ruviform_plugin_core::{ParamFlags, ParamWriteMeans};
use synvelis_player::routing_control::{
    FastControlBlockKind, FastControlOutcome, FastControlWrite,
};
use synvelis_project::{
    AutomationTimeScope, BeatPoint, ControlOwner, ParamMapping, ParameterRole, ParameterTargetId,
    TargetCapability, ValueKind,
};

fn bound_pair(
    root: &std::path::Path,
    entry: &PluginRegistryEntry,
    policy: ProductRoutingReattachPolicy,
) -> (SynvelisApp, Pair, ParameterTargetId) {
    std::fs::create_dir(root).unwrap();
    let bundle = root.join("project");
    let mut app = SynvelisApp::new(BackendReport::available(
        "test",
        "retained-bound-preset".into(),
    ));
    app.project_new(bundle.to_str().unwrap(), Some("retained bound pair"))
        .unwrap();
    let pair = [
        add_split_track(&mut app, root, entry, 0),
        add_split_track(&mut app, root, entry, 1),
    ];
    let controller = app.workspace_mut().session_mut().controller_mut();
    apply_project(
        controller,
        ProjectOp::AddParameterTarget {
            name: "actual retained gain".into(),
            owner: ControlOwner::Processor(pair[1].0),
            role: ParameterRole::ProcessorParam,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: Some(TargetCapability {
                param_id: 0,
                flags_bits: ParamFlags::AUTOMATABLE.bits(),
                min_value: 0.0,
                max_value: 2.0,
                default_value: 1.0,
            }),
            base: 0.5,
        },
    );
    let target = controller
        .live()
        .control
        .targets
        .values()
        .find(|row| row.name == "actual retained gain")
        .unwrap()
        .id;
    compose_product_routing_with_policy(&mut app, Some(bundle), policy).unwrap();
    (app, pair, target)
}

fn manual_write(
    target: ParameterTargetId,
    revision: ProjectRevision,
    frame: i64,
    value: f64,
) -> FastControlWrite {
    FastControlWrite {
        target,
        value,
        means: ParamWriteMeans::TimedEvent,
        position: MediaTime::new(frame, TimeBase::sample_rate(48_000).unwrap()),
        project_revision: revision,
        transport_generation: None,
    }
}

fn compare_scaled(actual: &[f32], reference: &[f32], gain: f32) {
    assert_eq!(actual.len(), reference.len());
    for (sample, source) in actual.iter().zip(reference) {
        assert_eq!(sample.to_bits(), (*source * gain).to_bits());
    }
}

#[test]
#[ignore = "requires actual same-lock generic VST3 Single runner/artifact"]
#[expect(
    clippy::too_many_lines,
    reason = "One complete actual retained control trajectory with independent PCM and physical receipts."
)]
fn real_stopped_retained_static_binding_accepts_only_current_manual_origin_gain() {
    struct Remove(PathBuf);
    impl Drop for Remove {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let scratch =
        synvelis_test_support::test_tmp_dir().join(format!("syn1837-bound-{}", std::process::id()));
    std::fs::create_dir(&scratch).unwrap();
    let _remove = Remove(scratch.clone());
    let (entry, policy) = registered_policy("test_stateful_single");
    let (mut app, pair, target) = bound_pair(&scratch.join("actual"), &entry, policy.clone());
    let (reference, _) = pair_app(&scratch.join("reference"), &entry, policy);
    run_initial(&app, &reference);
    let host = app.plugin_state_capture.as_ref().unwrap().preset_host();
    let engine = app.routing_engine.as_ref().unwrap().clone();
    assert_eq!(engine.control_report().unwrap().bound_targets, 1);
    assert!(engine.control_report().unwrap().unbound.is_empty());
    let (g0, old) = active_pair(&app, pair);
    let endpoint = engine.control_endpoint_detach_token(pair[1].0).unwrap();
    let old_state = actual_state(&host, old[1]);
    stop_pair(&app, &reference);
    physical_drain(&app, &host, g0, pair, [0, 0], PRESET_LOOKAHEAD + 5);
    let initial_revision = app.workspace().session().revision();
    let initial_project = app.workspace().session().project().clone();
    let layout = PresetLayout::Single;
    let class = PresetClassId::from_native_descriptor_id(entry.descriptor.id).unwrap();
    let file = encode_v1(&preset_blob(layout, 0.5), class, layout).unwrap();
    let preview = app
        .inspect_selected_vst3_preset(pair[0].1, &entry, layout, file.as_slice())
        .unwrap();
    assert!(
        app.apply_selected_vst3_preset(pair[0].1, &entry, &preview, b"invalid".as_slice())
            .is_err()
    );
    assert_eq!(active_pair(&app, pair), (g0, old));
    assert_eq!(app.workspace().session().project(), &initial_project);
    let adopted = app
        .apply_selected_vst3_preset(pair[0].1, &entry, &preview, file.as_slice())
        .unwrap();
    let project = app.workspace().session().project();
    let revision = app.workspace().session().revision();
    assert_eq!(revision, adopted.revision);
    assert_eq!(revision, ProjectRevision(initial_revision.0 + 1));
    let blocked = Some(FastControlOutcome::Blocked(
        FastControlBlockKind::StaleSurface,
    ));
    assert_eq!(
        engine.control_fast_control(project, manual_write(target, revision, 0, 0.75)),
        blocked
    );
    let (generation, handles) = drive_replacement(&app, &reference, &host, pair, old, 0.5);
    let span = u64::try_from((PRESET_LOOKAHEAD + 5) * PRESET_BLOCK).unwrap();
    let block_frames = u64::try_from(PRESET_BLOCK).unwrap();
    assert_eq!(engine.control_report().unwrap().bound_targets, 1);
    assert_eq!(
        engine.control_endpoint_detach_token(pair[1].0),
        Some(endpoint)
    );
    assert_eq!(handles[1], old[1]);
    assert_eq!(actual_state(&host, handles[1]), old_state);
    let target_state = actual_state(&host, handles[0]);
    physical_drain(
        &app,
        &host,
        generation,
        pair,
        [0, span],
        PRESET_LOOKAHEAD + 4,
    );
    stop_pair(&app, &reference);
    physical_drain(
        &app,
        &host,
        generation,
        pair,
        [span - block_frames, span * 2 - block_frames],
        1,
    );
    assert_eq!(
        engine.control_fast_control(project, manual_write(target, initial_revision, 0, 0.75)),
        blocked
    );
    assert_eq!(
        engine.control_fast_control(project, manual_write(target, revision, 1, 0.75)),
        blocked
    );
    let tick = engine
        .control_tick(
            project,
            BeatPoint::ZERO,
            manual_write(target, revision, 0, 0.5).position,
        )
        .unwrap();
    assert!(tick.gated);
    assert_eq!(tick.events, 0);
    let a = block(&app);
    let b = block(&reference);
    compare_channel(&a[1], &b[1]);
    compare_scaled(&a[0], &b[0], 0.5);
    assert_eq!(actual_state(&host, handles[1]), old_state);
    // Playback is no longer the explicit stopped-origin manual owner.
    assert_eq!(
        engine.control_fast_control(project, manual_write(target, revision, 0, 0.75)),
        blocked
    );
    stop_pair(&app, &reference);
    physical_drain(&app, &host, generation, pair, [span, span * 2], 2);
    // The old raw processor cursor has not reset. The actual observed
    // manual-origin command uses the existing timed-event transport plan,
    // not a device timestamp or a predicted physical frame.
    assert_eq!(
        engine.control_fast_control(project, manual_write(target, revision, 0, 0.25)),
        Some(FastControlOutcome::Delivered)
    );
    for i in 0..PRESET_LOOKAHEAD + 4 {
        let a = block(&app);
        let b = block(&reference);
        let expected = if i < PRESET_LOOKAHEAD { 1.0 } else { 0.5 };
        compare_scaled(&a[1], &b[1], expected);
        compare_scaled(&a[0], &b[0], 0.5);
    }
    physical_drain(
        &app,
        &host,
        generation,
        pair,
        [span + 2 * block_frames, 2 * span + 2 * block_frames],
        PRESET_LOOKAHEAD + 4,
    );
    assert_eq!(active_pair(&app, pair), (generation, handles));
    assert_eq!(
        engine.control_endpoint_detach_token(pair[1].0),
        Some(endpoint)
    );
    assert_eq!(actual_state(&host, handles[0]), target_state);
    assert_eq!(actual_state(&host, handles[1]), target_state);
    assert_ne!(actual_state(&host, handles[1]), old_state);
    assert_eq!(app.workspace().session().revision(), revision);
    assert_eq!(saved_ref_digest(&app, pair[0].0), adopted.adopted_digest);
}

//! Admission of MIDI delivery and device-clock commands on a live replacement.
use super::*;
use ruviform_media_core::{MidiChannel, MidiEvent, MidiGroup, MidiKind, MidiValue, NoteKey};
use synvelis_project::{MidiDivision, MidiTick};

#[test]
#[ignore = "requires locked VST3 artifact and dedicated runner"]
fn rt_live_midi_source_refuses_before_changing_the_project_or_graph() {
    let (mut f, policy) = ProjectFixture::new("live", PresetLayout::Single);
    compose_product_routing_with_policy(
        &mut f.app,
        Some(f.root.path().join("project")),
        policy.clone(),
    )
    .unwrap();
    f.play();
    f.app.transport_set(false);
    f.apply(&f.select()).unwrap();
    let controller = f.app.workspace_mut().session_mut().controller_mut();
    apply_project(
        controller,
        ProjectOp::AddMidiSource {
            division: MidiDivision::ppqn(960).unwrap(),
        },
    );
    let source_id = *controller.live().midi_sources.keys().next().unwrap();
    apply_project(
        controller,
        ProjectOp::AddMidiNote {
            source_id,
            key: 61,
            velocity: 100,
            start: MidiTick::new(0).unwrap(),
            len: MidiTick::new(240).unwrap(),
        },
    );
    assert!(controller.live().notes.is_empty());
    assert_eq!(controller.live().midi_sources[&source_id].notes.len(), 1);

    let (mut f, mut split) = reconnect(f, &policy);
    let device = split.control.device_input().unwrap();
    drop(split.callback.rt().output_reader(device).unwrap());
    assert_preset_pcm(&measure(&f, &mut split, BLOCKS), PRESET_SPAN, 0, 0, 0.5);
    let control = &split.control;
    let active = control.poll_activation().unwrap();
    let binding = gain_binding(&f, control);
    let handle = control.plugin_state_handles(binding.graph_generation)[0].handle;
    let host = f.app.plugin_state_capture.as_ref().unwrap().preset_host();
    settle_before_readback(&host.borrow(), handle);
    let before = saved_ref_digest(&f.app, f.processor);
    let controller = f.app.workspace().session().controller();
    let history: Vec<_> = controller.history_states().cloned().collect();
    let lease = controller.revision_lease();
    let (state, _) = staged_states(&f, 0.25);
    let token = control.control_endpoint_detach_token(f.processor).unwrap();
    let check = f.app.check_live_vst3_preset_graph(
        f.app.workspace().session().revision(),
        binding.graph_generation,
        token,
        &state,
    );
    assert!(
        matches!(
            &check,
            Err(Vst3PresetApplyError::GraphPreparation(
                RoutingFault::SpeculativeMismatch
            ))
        ),
        "{check:?}"
    );
    let result = f.apply(&f.select());
    assert!(
        matches!(&result, Err(Vst3PresetApplyError::Publication(reason))
        if reason.contains("SpeculativeMismatch")),
        "{result:?}"
    );
    assert!(lease.is_live());
    assert!(
        f.app
            .workspace()
            .session()
            .controller()
            .history_states()
            .eq(&history)
    );
    assert_eq!(saved_ref_digest(&f.app, f.processor), before);
    assert_eq!(control.poll_activation(), Some(active));
    assert_eq!(gain_binding(&f, control), binding);
    assert_eq!(
        control.plugin_state_handles(binding.graph_generation)[0].handle,
        handle
    );
    assert_preset_pcm(
        &measure(&f, &mut split, BLOCKS),
        PRESET_SPAN,
        0,
        PRESET_SPAN,
        0.5,
    );
}

fn note_on() -> MidiEvent {
    MidiEvent {
        group: MidiGroup::ZERO,
        channel: MidiChannel::new(0).unwrap(),
        kind: MidiKind::NoteOn {
            key: NoteKey::new(61).unwrap(),
            velocity: MidiValue::from_u7(100),
        },
    }
}

#[test]
#[ignore = "requires locked VST3 artifact and dedicated runner"]
fn rt_live_pending_midi_install_and_clear_leave_the_prepared_plan_untouched() {
    let mut r = Replacement::publish(PresetLayout::Single);
    let processor = r.f.processor;
    let project = r.f.app.workspace().session().project();
    let events = [(7, note_on())];
    let mut changed = project.clone();
    changed.tempo_map.revision += 1;
    let check = |dispatch: &mut synvelis_player::RoutingControlDispatch| {
        let saved = dispatch.last_plan(processor).unwrap().generation;
        let stage = dispatch.stage_midi_plan(project, processor, &events);
        let clear = dispatch.clear_midi_plan(project, processor);
        assert!(matches!(
            stage,
            Err(synvelis_player::MidiStageError::PresetActivationPending)
        ));
        assert!(matches!(
            clear,
            Err(synvelis_player::MidiStageError::PresetActivationPending)
        ));
        for requested in [events.to_vec(), vec![]] {
            let report = dispatch.sync_midi_plans(project, &[(processor, requested)].into());
            assert_eq!(report.staged, []);
            assert_eq!(report.cleared, []);
            assert_eq!(
                report.errors,
                [(
                    processor,
                    synvelis_player::MidiStageError::PresetActivationPending.to_string()
                )]
            );
        }
        let sync = dispatch.sync_musical_transport(&changed);
        assert_eq!(sync.refreshed, []);
        assert_eq!(dispatch.last_plan(processor).unwrap().generation, saved);
        assert_eq!(dispatch.staged_midi(processor).unwrap(), &[]);
    };
    r.split.control.with_control_dispatch(check).unwrap();
    assert_preset_pcm(
        &measure(&r.f, &mut r.split, BLOCKS),
        PRESET_SPAN,
        PRESET_SPAN,
        PRESET_SPAN,
        0.25,
    );
    settle_before_readback(&r.host.borrow(), r.handle);
    let control = &r.split.control;
    // The master fence and a child reply do not release the surface
    // until the activation ledger accepts both.
    assert_eq!(
        control.rt_status().active_generation,
        r.next.graph_generation
    );
    control.with_control_dispatch(check).unwrap();
    assert!(matches!(
        control.poll_activation().unwrap().state,
        RoutingActivationState::Active { .. }
    ));
    {
        let _busy = r.host.borrow_mut();
        control.with_control_dispatch(check).unwrap();
    }
    control
        .with_control_dispatch(|dispatch| {
            let sync = dispatch.sync_musical_transport(&changed);
            assert_eq!(sync.refreshed, [processor]);
            dispatch
                .stage_midi_plan(project, processor, &events)
                .unwrap();
            assert_eq!(dispatch.staged_midi(processor).unwrap(), &events);
            dispatch.clear_midi_plan(project, processor).unwrap();
            assert_eq!(dispatch.staged_midi(processor).unwrap(), &[]);
        })
        .unwrap();
}

#[test]
#[ignore = "requires locked VST3 artifact and dedicated runner"]
fn rt_live_clock_restart_cannot_cross_the_master_fence() {
    let mut r = Replacement::publish(PresetLayout::Single);
    assert_silent(&measure(&r.f, &mut r.split, 1));
    let generation = r.split.control.rt_status().active_generation;
    assert_eq!(generation, r.next.graph_generation);
    let check = |dispatch: &mut synvelis_player::RoutingControlDispatch| {
        let prior = dispatch.clock_epoch(r.f.processor).unwrap();
        assert!(matches!(
            dispatch.restart_clock(256, Some(generation)),
            Err(synvelis_player::ClockRestartError::RetainedCursorRequiresRebuild)
        ));
        assert_eq!(dispatch.clock_epoch(r.f.processor), Some(prior));
    };
    r.split.control.with_control_dispatch(check).unwrap();
    assert_eq!(
        r.split.control.poll_activation().unwrap().state,
        r.published.graph.state
    );
    assert_preset_pcm(
        &measure(&r.f, &mut r.split, PRESET_LOOKAHEAD),
        PRESET_LOOKAHEAD * PRESET_BLOCK,
        PRESET_SPAN,
        PRESET_SPAN + PRESET_BLOCK,
        0.25,
    );
    assert!(matches!(
        r.split.control.poll_activation().unwrap().state,
        RoutingActivationState::Active { .. }
    ));
    r.split.control.with_control_dispatch(check).unwrap();
}

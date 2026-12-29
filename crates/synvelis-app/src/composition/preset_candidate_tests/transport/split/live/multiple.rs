//! Two independent clip consumers feeding a single master insert.
use super::*;
use crate::composition::preset_candidate_tests::targeted::{add_channel_track, assert_channel};
use ruviform_plugin_core::{ParamEvent, ParamValue, ParamWriteMeans, TimedParamEvent};
use synvelis_player::{BindingError, FastControlOutcome, FastControlWrite};

// A non-block-aligned source start distinguishes a reset or crossover.
const STARTS: [usize; 2] = [0, 137];

pub(super) fn fixture(layout: PresetLayout) -> (ProjectFixture, SessionRoutingSplit) {
    let (mut f, policy) = ProjectFixture::with_processor("live-tracks", layout, |app, _, entry| {
        insert_selected(app, entry)
    });
    add_gain_target(&mut f.app, f.processor, 0);
    // Establish an authored predecessor on the master before adding tracks.
    compose_product_routing_with_policy(
        &mut f.app,
        Some(f.root.path().join("project")),
        policy.clone(),
    )
    .unwrap();
    f.app.transport_set(true);
    let silence = render_preset_blocks(&f.app);
    assert!(silence.iter().flatten().all(|sample| sample.to_bits() == 0));
    f.app.transport_set(false);
    let preview = f.select();
    f.apply(&preview).unwrap();
    for (channel, start) in STARTS.into_iter().enumerate() {
        add_channel_track(&mut f.app, f.root.path(), channel, start);
    }
    reconnect(f, &policy)
}

pub(super) fn assert_pcm(
    pcm: &[Vec<f32>; 2],
    frames: usize,
    first: usize,
    gain: impl Fn(usize) -> f32,
) {
    for (channel, plane) in pcm.iter().enumerate() {
        assert_eq!(plane.len(), frames);
        for (block, samples) in plane.chunks(PRESET_BLOCK).enumerate() {
            let start = block
                .checked_sub(PRESET_LOOKAHEAD)
                .map(|n| STARTS[channel] + first + n * PRESET_BLOCK);
            assert_channel(samples, channel, start, gain(block));
        }
    }
}

pub(super) fn assert_reopened(f: &mut ProjectFixture) {
    assert_pcm(&render_preset_blocks(&f.app), PRESET_SPAN, 0, |_| 0.25);
    let (_, endpoint) = active_preset_endpoint(&f.app, f.processor);
    let host = f.app.plugin_state_capture.as_ref().unwrap().preset_host();
    assert_old_state(&host, endpoint.handle, f.layout, 0.25);
    assert_control_bindings(&f.app, 1);
    // Reopening installs the manual owner. Its stopped transaction still
    // requires a single playback when it would have to seek fresh readers.
    f.app.transport_set(false);
    f.assert_stopped(PRESET_SPAN);
    f.file = gain_file(&f.entry, f.layout, 0.5);
    let preview = f.select();
    let lease = f.app.workspace().session().controller().revision_lease();
    assert!(matches!(
        f.apply(&preview),
        Err(Vst3PresetApplyError::UnsupportedBoundary)
    ));
    assert!(lease.is_live());
    assert_old_state(&host, endpoint.handle, f.layout, 0.25);
}

#[test]
#[ignore = "requires locked VST3 artifact and runner"]
fn rt_live_single_switches_both_track_playbacks() {
    transaction(PresetLayout::Single, None, Playback::TwoTracks);
}

#[test]
#[ignore = "requires locked VST3 artifact and runner with distributed restore gate"]
fn rt_live_distributed_switches_both_tracks_while_playing() {
    super::super::super::gates::with_state_gate("live-tracks", "restore", |dir| {
        std::fs::write(dir.join("process-armed"), b"").unwrap();
        transaction(PresetLayout::Distributed, Some(dir), Playback::TwoTracks);
    });
}

fn reject_missing_playback(f: &mut ProjectFixture, preview: &Vst3PresetPreview) {
    let project = f.app.workspace().session().project();
    let clip = project.clips.values().next_back().unwrap();
    let digest = &project.sources[&clip.source_id].content_digest;
    let media = synvelis_player::open_blob_verified(&f.root.path().join("project/media"), digest)
        .unwrap()
        .path;
    // Keep both running readers alive. Only a fresh preparation loses a source.
    let detached = f.root.path().join("detached.wav");
    std::fs::rename(&media, &detached).unwrap();
    let result = f.apply(preview);
    std::fs::rename(&detached, &media).unwrap();
    assert!(
        matches!(&result, Err(Vst3PresetApplyError::Publication(reason))
            if reason.contains("directly playable")),
        "{result:?}"
    );
}

fn check_unpublished(f: &mut ProjectFixture, control: &SessionRoutingControl) {
    let active = control.receipt().unwrap();
    let generation = active.observed_active_generation.unwrap();
    let token = control.control_endpoint_detach_token(f.processor).unwrap();
    let map = control.source_map().unwrap();
    let [left, right] = &map.playback_bindings[..] else {
        panic!("expected two playback nodes")
    };
    assert_ne!(left.node_id, right.node_id);
    assert_ne!(left.destination, right.destination);
    assert_ne!(left.content, right.content);
    assert_eq!(map.generation, generation);
    let session = f.app.workspace().session();
    let project = session.project().clone();
    let history: Vec<_> = session.controller().history_states().cloned().collect();
    let lease = session.controller().revision_lease();
    let prior = project.plugin_instances.instances[&f.processor]
        .authored_state
        .as_ref()
        .unwrap();
    let mut store = f.app.store.as_ref().unwrap().plugin_state_store().unwrap();
    let candidate = PluginPresetStateRef::stage(
        &mut store,
        prior.target().clone(),
        &preset_blob(f.layout, 0.25),
    )
    .unwrap();
    let checked = f
        .app
        .check_live_vst3_preset_graph(session.revision(), generation, token, &candidate)
        .unwrap();
    assert_eq!(checked.digest, candidate.digest());
    assert_eq!(checked.active_generation, generation);
    assert!(checked.discarded_generation > generation);
    assert!(
        control
            .plugin_state_handles(checked.discarded_generation)
            .is_empty()
    );
    let unchanged = |f: &ProjectFixture| {
        let session = f.app.workspace().session();
        assert!(lease.is_live());
        assert_eq!(session.project(), &project);
        assert!(session.controller().history_states().eq(&history));
        assert_eq!(control.poll_activation().as_ref(), Some(&active));
        assert_eq!(control.source_map().as_ref(), Some(&map));
        assert_eq!(
            control.control_endpoint_detach_token(f.processor),
            Some(token)
        );
        let host = f.app.plugin_state_capture.as_ref().unwrap().preset_host();
        let [old] = control.plugin_state_handles(generation)[..] else {
            panic!("missing predecessor")
        };
        assert_old_state(&host, old.handle, f.layout, 0.5);
    };
    unchanged(f);
    let preview = f.select();
    reject_missing_playback(f, &preview);
    unchanged(f);
    fill_command_batch(control);
    assert!(
        matches!(f.apply(&preview), Err(Vst3PresetApplyError::Publication(reason))
        if reason.contains("CommandChannelFull"))
    );
    unchanged(f);
}

fn deliver_gain(
    f: &ProjectFixture,
    control: &SessionRoutingControl,
    current: &PluginParameterBinding,
    position: ruviform_media_core::MediaTime,
) {
    let session = f.app.workspace().session();
    let write = FastControlWrite {
        target: current.synvelis_target,
        value: 0.375,
        means: ParamWriteMeans::TimedEvent,
        position,
        project_revision: session.revision(),
        transport_generation: None,
    };
    assert_eq!(
        control.control_fast_control(session.project(), write),
        Some(FastControlOutcome::Delivered)
    );
}

#[test]
#[ignore = "requires locked VST3 artifact and runner"]
fn rt_live_two_tracks_reject_retired_gain_and_hear_only_the_new_write() {
    let (
        mut f,
        SessionRoutingSplit {
            control,
            mut callback,
        },
    ) = fixture(PresetLayout::Single);
    let device = control.device_input().unwrap();
    drop(callback.rt().output_reader(device).unwrap());
    let host = f.app.plugin_state_capture.as_ref().unwrap().preset_host();
    let mut pump = |pcm: &mut [Vec<f32>; 2], block| {
        let _ = control.pump_prefetch();
        measured_block(&mut callback, device, pcm, block);
        await_split_submit(&control, &host.borrow());
        assert!(control.collect() > 0);
        assert_eq!(control.rt_status().fault_flags, 0);
    };
    let blocks = PRESET_SPAN / PRESET_BLOCK;
    let mut old_pcm = std::array::from_fn(|_| vec![0.0; 2 * PRESET_SPAN]);
    for block in 0..blocks {
        pump(&mut old_pcm, block);
    }
    let active = control
        .poll_activation()
        .unwrap()
        .observed_active_generation
        .unwrap();
    let old = gain_binding(&f, &control);
    assert_eq!(old.graph_generation, active);
    check_unpublished(&mut f, &control);
    for block in blocks..2 * blocks {
        pump(&mut old_pcm, block);
    }
    assert_pcm(&old_pcm, 2 * PRESET_SPAN, 0, |_| 0.5);
    let preview = f.select();
    let next = f
        .apply(&preview)
        .unwrap()
        .graph
        .published_generation
        .unwrap();
    let current = gain_binding(&f, &control);
    assert_eq!(current.graph_generation, next);
    assert_ne!(next, active);
    let position = ruviform_media_core::MediaTime::new(0, control.control_frame_base().unwrap());
    let stale = TimedParamEvent {
        position,
        event: ParamEvent {
            param_id: old.plugin_param,
            value: ParamValue::new(0.625).unwrap(),
        },
    };
    let replay = |binding| {
        let observed = control.rt_status().active_generation;
        control
            .with_control_dispatch(|d| {
                d.dispatch_binding_write(f.processor, binding, &stale, Some(observed))
            })
            .unwrap()
    };
    assert_eq!(control.rt_status().active_generation, active);
    assert!(replay(&old).unwrap().is_none());
    assert!(replay(&current).unwrap().is_none());
    let total = blocks + PRESET_LOOKAHEAD;
    let mut pcm = std::array::from_fn(|_| vec![0.0; total * PRESET_BLOCK]);
    for block in 0..PRESET_LOOKAHEAD {
        pump(&mut pcm, block);
        let warmup = control.poll_activation().unwrap();
        assert!(matches!(
            warmup.state,
            RoutingActivationState::Published { .. }
        ));
        assert_eq!(warmup.last_good_generation, Some(active));
        assert!(replay(&old).unwrap().is_none());
        assert!(replay(&current).unwrap().is_none());
    }
    pump(&mut pcm, PRESET_LOOKAHEAD);
    let receipt = control.poll_activation().unwrap();
    assert_eq!(receipt.observed_active_generation, Some(next));
    assert!(
        matches!(receipt.state, RoutingActivationState::Active { generation, .. } if generation == next)
    );
    deliver_gain(&f, &control, &current, position);
    assert!(
        matches!(replay(&old), Err(BindingError::GraphGeneration { expected, actual })
        if expected == next && actual == active)
    );
    assert_eq!(control.with_control_dispatch(|d| d.queue_depth()), Some(0));
    for block in PRESET_LOOKAHEAD + 1..total {
        pump(&mut pcm, block);
    }
    // Every submit up through the first due output used the preset. Only
    // later submits can hear 0.375 normalized (0.75 plain), never the stale 1.25.
    assert_pcm(&pcm, total * PRESET_BLOCK, 2 * PRESET_SPAN, |block| {
        if block <= 2 * PRESET_LOOKAHEAD {
            0.25
        } else {
            0.75
        }
    });
}

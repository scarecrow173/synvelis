//! Product App finite same-owner two-plugin target-only transaction.
use super::*;
use ruviform_plugin_host::{ProcessOutcomeProvenance, ProcessOutcomeSubstitution, RunnerSharing};
use std::sync::atomic::AtomicBool;
use synvelis_player::{
    fixture::{fixture_sample_f32, wav_pcm16},
    import::{ImportRequest, import_local},
};
use synvelis_project::{
    ClipExtent, ClipPlacement, ClipPlayback, MediaDuration, MediaTimeValue, PlaybackMapping,
    SourceFrame, SourceRange, TimeAnchor,
};

type Pair = [(ProcessorId, PluginInstanceId); 2];

#[path = "targeted/history.rs"]
mod history;

pub(super) fn add_channel_track(
    app: &mut SynvelisApp,
    root: &std::path::Path,
    channel: usize,
    source_start: usize,
) -> synvelis_project::StripId {
    let path = root.join(format!("channel-{channel}.wav"));
    let mut bytes = wav_pcm16(2, 48_000, PRESET_SOURCE_FRAMES);
    let (frames, remainder) = bytes[44..].as_chunks_mut::<4>();
    assert_eq!(remainder, [] as [u8; 0]);
    for frame in frames {
        let off = (1 - channel) * 2;
        frame[off..off + 2].fill(0);
    }
    std::fs::write(&path, bytes).unwrap();
    let controller = app.workspace_mut().session_mut().controller_mut();
    let src = import_local(
        controller,
        &ImportRequest {
            path,
            staging_root: root.join("staging"),
            media_root: root.join("project/media"),
            resume: None,
        },
    )
    .unwrap()
    .commit
    .source_id;
    apply_project(
        controller,
        ProjectOp::AddTrack {
            name: format!("channel {channel}"),
        },
    );
    let track = *controller.live().tracks.keys().next_back().unwrap();
    apply_project(controller, ProjectOp::AddTrackStrip { track_id: track });
    apply_project(controller, ProjectOp::AddLane { track_id: track });
    let lane = controller.live().tracks[&track].lane_ids[0];
    let start = i64::try_from(source_start).unwrap();
    let end = i64::try_from(PRESET_SOURCE_FRAMES).unwrap();
    apply_project(
        controller,
        ProjectOp::AddClip {
            lane_id: lane,
            source_id: src,
            placement: ClipPlacement {
                anchor: TimeAnchor::Absolute(MediaTimeValue::new(0, 1, 48_000).unwrap()),
                extent: ClipExtent::Absolute(MediaDuration::new(end - start, 1, 48_000).unwrap()),
            },
            playback: ClipPlayback {
                source_region: SourceRange::try_new(
                    SourceFrame::new(start).unwrap(),
                    SourceFrame::new(end).unwrap(),
                )
                .unwrap(),
                mapping: PlaybackMapping::Natural,
            },
        },
    );
    controller.live().routing.strip_of_track(track).unwrap().id
}

fn add_split_track(
    app: &mut SynvelisApp,
    root: &std::path::Path,
    entry: &PluginRegistryEntry,
    channel: usize,
) -> (ProcessorId, PluginInstanceId) {
    let strip = add_channel_track(app, root, channel, 0);
    let controller = app.workspace_mut().session_mut().controller_mut();
    apply_project(
        controller,
        ProjectOp::InsertProcessor {
            strip_id: strip,
            index: 0,
            name: entry.descriptor.name.into(),
            binding: ProcessorBinding::Resolved(PluginRef {
                descriptor: entry.descriptor.id.into(),
                version: entry.descriptor.version.into(),
                capability_revision: 0,
            }),
            sidechain_input: false,
        },
    );
    let processor = controller
        .live()
        .routing
        .processors
        .keys()
        .next_back()
        .copied()
        .unwrap();
    (
        processor,
        controller.live().plugin_instances.instances[&processor].id,
    )
}
fn pair_app(
    root: &std::path::Path,
    entry: &PluginRegistryEntry,
    policy: ProductRoutingReattachPolicy,
) -> (SynvelisApp, Pair) {
    std::fs::create_dir(root).unwrap();
    let bundle = root.join("project");
    let mut app = SynvelisApp::new(BackendReport::available("test", "targeted-preset".into()));
    app.project_new(bundle.to_str().unwrap(), Some("targeted pair"))
        .unwrap();
    let pair = [
        add_split_track(&mut app, root, entry, 0),
        add_split_track(&mut app, root, entry, 1),
    ];
    compose_product_routing_with_policy(&mut app, Some(bundle), policy).unwrap();
    (app, pair)
}
// Pace both manual graphs by their actual replies, including the extra
// seek call. Only the PCM and physical reports below certify output.
fn drive_pair<T>(
    app: &SynvelisApp,
    drive: impl FnOnce(&crate::engine::SessionRoutingEngine) -> T,
) -> T {
    let engine = app.routing_engine.as_ref().unwrap();
    let host = app.plugin_state_capture.as_ref().unwrap().preset_host();
    let generation = engine.receipt().unwrap().published_generation.unwrap();
    let endpoints = engine.plugin_state_handles(generation);
    assert_eq!(endpoints.len(), 2);
    let expected: Vec<_> = endpoints
        .into_iter()
        .map(|endpoint| {
            let handle = endpoint.handle;
            let prior = host.borrow().audio_counters(handle).unwrap();
            (handle, prior.submitted_blocks + 1)
        })
        .collect();
    let result = drive(engine);
    for (handle, count) in expected {
        await_staged(&mut host.borrow_mut(), handle, count);
    }
    result
}

fn block(app: &SynvelisApp) -> Vec<Vec<f32>> {
    let result = drive_pair(app, |engine| engine.run(1, PumpPolicy::Every(1)).unwrap());
    assert_eq!(result.frames, PRESET_BLOCK as u64);
    result.pcm
}

// At the new origin a retained endpoint still owes the last input and
// the silent seek drain. A replacement is in latency warmup instead.
fn source_frame(i: usize, retained: bool) -> Option<usize> {
    if i == 0 && retained {
        Some(PRESET_SPAN - PRESET_BLOCK)
    } else {
        i.checked_sub(PRESET_LOOKAHEAD).map(|k| k * PRESET_BLOCK)
    }
}
pub(super) fn assert_channel(samples: &[f32], ch: usize, start: Option<usize>, gain: f32) {
    assert_eq!(samples.len(), PRESET_BLOCK);
    for (i, x) in samples.iter().enumerate() {
        let expected = start.map_or(0.0, |start| fixture_sample_f32(ch, start + i) * gain);
        assert_eq!(
            x.to_bits(),
            expected.to_bits(),
            "channel {ch}, source {start:?} offset {i}"
        );
    }
}
fn compare_channel(a: &[f32], b: &[f32]) {
    assert_eq!(
        a.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
        b.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
    );
}
fn active_pair(app: &SynvelisApp, pair: Pair) -> (u64, [PluginHandle; 2]) {
    let engine = app.routing_engine.as_ref().unwrap();
    let receipt = engine.receipt().unwrap();
    let RoutingActivationState::Active { generation, .. } = receipt.state else {
        panic!("real Active expected: {receipt:?}")
    };
    let endpoints = engine.plugin_state_handles(generation);
    assert_eq!(endpoints.len(), 2);
    assert_eq!(engine.control_generation(), Some(generation));
    assert_eq!(
        engine.control_report().unwrap().controlled_processors,
        pair.map(|x| x.0)
    );
    (
        generation,
        pair.map(|(processor, _)| {
            endpoints
                .iter()
                .find(|e| e.processor == processor)
                .unwrap()
                .handle
        }),
    )
}
fn actual_state(host: &Rc<RefCell<PluginHost>>, handle: PluginHandle) -> Vec<u8> {
    let HostReply::State { bytes } = host
        .borrow_mut()
        .execute(HostCommand::SaveState { handle })
        .unwrap()
    else {
        panic!("actual state")
    };
    bytes
}
fn physical_drain(
    app: &SynvelisApp,
    host: &Rc<RefCell<PluginHost>>,
    generation: u64,
    pair: Pair,
    starts: [u64; 2],
    blocks: usize,
) {
    let engine = app.routing_engine.as_ref().unwrap();
    let drain = PluginReportDrain::new(Rc::clone(host));
    let report = engine
        .control_drain_reports(&drain)
        .unwrap()
        .process_outcomes;
    assert!(!report.inactive_gated && !report.generation_gated);
    assert_eq!(report.nodes_drained, 2);
    assert_eq!(report.outcomes.len(), blocks * 2);
    assert!(
        report
            .loss_brackets
            .iter()
            .all(|b| b.outcome_overflows_before == 0 && b.outcome_overflows_after == 0)
    );
    for (ch, (processor, _)) in pair.iter().enumerate() {
        let outcome = report
            .outcomes
            .iter()
            .filter(|o| o.processor == *processor)
            .collect::<Vec<_>>();
        assert_eq!(outcome.len(), blocks);
        for (i, o) in outcome.iter().enumerate() {
            assert_eq!(o.generation, generation);
            assert_eq!(
                o.report.start,
                starts[ch] + u64::try_from(i * PRESET_BLOCK).unwrap()
            );
            assert_eq!(usize::try_from(o.report.frames).unwrap(), PRESET_BLOCK);
            assert_eq!(
                o.endpoint_detach_token,
                engine.control_endpoint_detach_token(*processor)
            );
            let expected = if o.report.start < (PRESET_LOOKAHEAD * PRESET_BLOCK) as u64 {
                ProcessOutcomeProvenance::Substituted(ProcessOutcomeSubstitution::LatencyWarmup)
            } else {
                ProcessOutcomeProvenance::Observed
            };
            assert_eq!(o.report.provenance, expected);
        }
    }
}
fn stop_pair(app: &SynvelisApp) {
    drive_pair(app, |engine| {
        engine.stop_manual_targeted_test_at_origin();
        let _ = engine.control_drain_observations();
    });
}

fn stop_and_drain(app: &SynvelisApp, pair: Pair, starts: [u64; 2]) -> [PluginHandle; 2] {
    stop_pair(app);
    let (generation, handles) = active_pair(app, pair);
    let host = app.plugin_state_capture.as_ref().unwrap().preset_host();
    physical_drain(app, &host, generation, pair, starts, PRESET_LOOKAHEAD + 5);
    handles
}
fn run_initial(app: &SynvelisApp, reference: &SynvelisApp) {
    for i in 0..PRESET_LOOKAHEAD + 4 {
        let a = block(app);
        let b = block(reference);
        for ch in 0..2 {
            compare_channel(&a[ch], &b[ch]);
            assert_channel(&a[ch], ch, source_frame(i, false), 1.0);
        }
    }
}
fn drive_replacement(
    app: &SynvelisApp,
    reference: &SynvelisApp,
    host: &Rc<RefCell<PluginHost>>,
    pair: Pair,
    old: [PluginHandle; 2],
    gain: f32,
) -> (u64, [PluginHandle; 2]) {
    let engine = app.routing_engine.as_ref().unwrap();
    let receipt = engine.receipt().unwrap();
    let RoutingActivationState::Published { generation, .. } = receipt.state else {
        panic!("expected only Published before real processing")
    };
    assert_eq!(engine.control_generation(), Some(generation));
    let pending = engine.plugin_state_handles(generation);
    assert_eq!(pending.len(), 2);
    assert_eq!(
        pending
            .iter()
            .find(|e| e.processor == pair[1].0)
            .unwrap()
            .handle,
        old[1]
    );
    assert_eq!(
        host.borrow().lifecycle_state(old[0]),
        Some(LifecycleState::Processing)
    );
    let drain = PluginReportDrain::new(Rc::clone(host));
    let gated = engine.control_drain_reports(&drain).unwrap();
    assert!(gated.inactive_gated && gated.process_outcomes.inactive_gated);
    for i in 0..PRESET_LOOKAHEAD + 4 {
        let a = block(app);
        let b = block(reference);
        compare_channel(&a[1], &b[1]);
        assert_channel(&b[1], 1, source_frame(i, true), 1.0);
        assert_channel(&a[0], 0, source_frame(i, false), gain);
        if i == 0 {
            assert_eq!(host.borrow().lifecycle_state(old[0]), None);
        }
    }
    let (observed, handles) = active_pair(app, pair);
    assert_eq!(observed, generation);
    assert_ne!(handles[0], old[0]);
    assert_eq!(handles[1], old[1]);
    assert_eq!(
        host.borrow().lifecycle_state(handles[1]),
        Some(LifecycleState::Processing)
    );
    (generation, handles)
}

#[test]
#[ignore = "requires actual same-lock generic VST3 Single runner/artifact"]
#[expect(clippy::too_many_lines)] // one product App history and continuous independent retained source
fn real_stopped_two_track_targeted_preset_apply_undo_redo_preserves_nontarget() {
    let root = preset_scratch("two-track");
    let scratch = root.path();
    let (entry, policy) = registered_policy("test_stateful_single");
    let (mut app, pair) = pair_app(&scratch.join("actual"), &entry, policy.clone());
    let (reference, reference_pair) = pair_app(&scratch.join("reference"), &entry, policy.clone());
    run_initial(&app, &reference);
    let host = app.plugin_state_capture.as_ref().unwrap().preset_host();
    let (original_generation, old) = active_pair(&app, pair);
    assert_eq!(
        host.borrow().runner_sharing(old[0]).unwrap(),
        RunnerSharing::Bundled { co_residents: 1 }
    );
    assert_eq!(
        host.borrow().runner_sharing(old[1]).unwrap(),
        RunnerSharing::Bundled { co_residents: 1 }
    );
    let endpoint = app
        .routing_engine
        .as_ref()
        .unwrap()
        .control_endpoint_detach_token(pair[1].0)
        .unwrap();
    let non_target_state = actual_state(&host, old[1]);
    stop_and_drain(&app, pair, [0, 0]);
    stop_and_drain(&reference, reference_pair, [0, 0]);
    let before = app.workspace().session().project().clone();
    let revision = app.workspace().session().revision();
    let history = app
        .workspace()
        .session()
        .controller()
        .history_states()
        .count();
    let layout = PresetLayout::Single;
    let class = PresetClassId::from_native_descriptor_id(entry.descriptor.id).unwrap();
    let file = encode_v1(&preset_blob(layout, 0.5), class, layout).unwrap();
    let preview = app
        .inspect_selected_vst3_preset(pair[0].1, &entry, layout, file.as_slice())
        .unwrap();
    assert!(
        app.apply_selected_vst3_preset_with_cancel(
            pair[0].1,
            &entry,
            &preview,
            file.as_slice(),
            &AtomicBool::new(true)
        )
        .is_err()
    );
    assert!(
        app.apply_selected_vst3_preset(pair[0].1, &entry, &preview, b"different input".as_slice())
            .is_err()
    );
    assert_eq!(app.workspace().session().project(), &before);
    assert_eq!(app.workspace().session().revision(), revision);
    assert_eq!(
        app.workspace()
            .session()
            .controller()
            .history_states()
            .count(),
        history
    );
    assert_eq!(active_pair(&app, pair), (original_generation, old));

    let adopted = app
        .apply_selected_vst3_preset(pair[0].1, &entry, &preview, file.as_slice())
        .unwrap();
    assert_eq!(adopted.revision, ProjectRevision(revision.0 + 1));
    assert_eq!(
        app.workspace()
            .session()
            .controller()
            .history_states()
            .count(),
        history + 1
    );
    let (g1, h1) = drive_replacement(&app, &reference, &host, pair, old, 0.5);
    let span = u64::try_from((PRESET_LOOKAHEAD + 5) * PRESET_BLOCK).unwrap();
    physical_drain(&app, &host, g1, pair, [0, span], PRESET_LOOKAHEAD + 4);
    assert_eq!(
        app.routing_engine
            .as_ref()
            .unwrap()
            .control_endpoint_detach_token(pair[1].0),
        Some(endpoint)
    );
    assert_eq!(actual_state(&host, h1[1]), non_target_state);

    stop_pair(&app);
    stop_and_drain(&reference, reference_pair, [span; 2]);
    let undone = app.op_project_undo().unwrap();
    assert_eq!(
        undone["preset_publication"]["digest"],
        adopted.previous_digest.to_string()
    );
    assert_eq!(
        app.workspace().session().revision(),
        ProjectRevision(revision.0 + 2)
    );
    let (g2, h2) = drive_replacement(&app, &reference, &host, pair, h1, 1.0);
    physical_drain(&app, &host, g2, pair, [0, span * 2], PRESET_LOOKAHEAD + 4);
    assert_eq!(
        app.routing_engine
            .as_ref()
            .unwrap()
            .control_endpoint_detach_token(pair[1].0),
        Some(endpoint)
    );
    assert_eq!(actual_state(&host, h2[1]), non_target_state);

    stop_pair(&app);
    stop_and_drain(&reference, reference_pair, [span * 2; 2]);
    let redone = app.op_project_redo().unwrap();
    assert_eq!(
        redone["preset_publication"]["digest"],
        adopted.adopted_digest.to_string()
    );
    assert_eq!(
        app.workspace().session().revision(),
        ProjectRevision(revision.0 + 3)
    );
    let (g3, h3) = drive_replacement(&app, &reference, &host, pair, h2, 0.5);
    physical_drain(&app, &host, g3, pair, [0, span * 3], PRESET_LOOKAHEAD + 4);
    stop_and_drain(&reference, reference_pair, [span * 3; 2]);
    assert_eq!(h3[1], old[1]);
    assert_eq!(actual_state(&host, h3[1]), non_target_state);
    assert_eq!(
        app.workspace()
            .session()
            .controller()
            .history_states()
            .count(),
        history + 1
    );
    assert_eq!(saved_ref_digest(&app, pair[0].0), adopted.adopted_digest);
    assert!(
        app.workspace()
            .session()
            .project()
            .plugin_instances
            .instances[&pair[1].0]
            .authored_state
            .is_none()
    );
    app.project_save().unwrap();
    let bundle = scratch.join("actual/project");
    drop(host);
    drop(app);
    let mut reopened = SynvelisApp::new(BackendReport::available("test", "targeted-reopen".into()));
    compose_product_routing_with_policy(&mut reopened, None, policy).unwrap();
    reopened.project_open(bundle.to_str().unwrap()).unwrap();
    assert_eq!(
        saved_ref_digest(&reopened, pair[0].0),
        adopted.adopted_digest
    );
    for i in 0..PRESET_LOOKAHEAD + 4 {
        let a = block(&reopened);
        let source = source_frame(i, false);
        assert_channel(&a[0], 0, source, 0.5);
        assert_channel(&a[1], 1, source, 1.0);
    }
    active_pair(&reopened, pair);
}

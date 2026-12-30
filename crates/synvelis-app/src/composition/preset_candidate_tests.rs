//! Actual ABI candidate qualification, with the product routing engine
//! manually pumped and explicitly quiesced by the test driver.
use super::*;
use crate::{
    plugin_registry::{
        ExplicitPluginArtifact, ExplicitPluginRegistry, PluginArtifactFormat, PluginRegistryEntry,
    },
    vstpreset::{Vst3PresetCandidateError, Vst3PresetPreview, Vst3PresetPreviewError},
};
use ruviform_plugin_core::{AdapterIdentity, ArtifactSha256, L1ArtifactLaunch, sha256_hex};
use ruviform_plugin_host::L1ArtifactLauncher;
use ruviform_plugin_vst3::preset::{PresetClassId, PresetLayout, encode_v1};
use ruviform_ui::BackendReport;
use std::time::{Duration, Instant};
use synvelis_player::driver::PumpPolicy;
use synvelis_project::{Command, PluginInstanceId, PluginRef, ProjectOp};

struct FixtureRun {
    app: SynvelisApp,
    composition: StatefulRoutingComposition,
    entry: PluginRegistryEntry,
    selected: PluginInstanceId,
    endpoint: PluginStateEndpoint,
    generation: u64,
    root: tempfile::TempDir,
}

fn artifact_receipt(key: &str) -> (PathBuf, ArtifactSha256) {
    let path = PathBuf::from(std::env::var_os(key).expect(key))
        .canonicalize()
        .unwrap();
    let receipt_key = format!("{key}_SHA256");
    let sha = ArtifactSha256::new(std::env::var(&receipt_key).expect(&receipt_key)).unwrap();
    assert_eq!(sha256_hex(&std::fs::read(&path).unwrap()), sha.as_str());
    (path, sha)
}

fn insert_selected(
    app: &mut SynvelisApp,
    entry: &PluginRegistryEntry,
) -> (ProcessorId, PluginInstanceId) {
    let controller = app.workspace_mut().session_mut().controller_mut();
    let strip = controller.live().routing.strips.values().next().unwrap().id;
    controller
        .apply(Command {
            expected_revision: controller.live_revision(),
            op: ProjectOp::InsertProcessor {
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
        })
        .unwrap();
    let (&processor, identity) = controller
        .live()
        .plugin_instances
        .instances
        .iter()
        .next()
        .unwrap();
    (processor, identity.id)
}

fn fixture_run(name: &str) -> FixtureRun {
    let (artifact, artifact_sha) = artifact_receipt("SYNVELIS_PRESET_VST3_ARTIFACT");
    let (runner, _) = artifact_receipt("SYNVELIS_PRESET_VST3_RUNNER");
    let registry = ExplicitPluginRegistry::load([ExplicitPluginArtifact {
        format: PluginArtifactFormat::Vst3,
        path: artifact.clone(),
    }])
    .unwrap();
    let entry = registry
        .entries()
        .iter()
        .find(|entry| entry.descriptor.name == name)
        .unwrap()
        .clone();
    let launch = L1ArtifactLaunch::new(
        artifact,
        artifact_sha,
        AdapterIdentity::new("vst3").unwrap(),
    );
    let spec = L1ArtifactLauncher::new(entry.descriptor, runner.into_os_string(), launch)
        .out_of_process_spec();

    let root = preset_scratch(name);
    std::fs::create_dir(root.path().join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available("test", "sv1439".to_owned()));
    let (processor, selected) = insert_selected(&mut app, &entry);
    let composition = compose_routing_engine_with_state_capture(
        &mut app,
        product_engine_config(root.path().join("media")),
        vec![ProductOutOfProcessPlugin {
            spec,
            params: Vec::new(),
        }],
        Vec::new(),
    )
    .unwrap();
    let session = app.workspace_mut().session_mut();
    session
        .apply(
            ProjectOp::SetProjectName { name: name.into() },
            session.revision(),
        )
        .unwrap();
    composition.engine().run(1, PumpPolicy::Every(1)).unwrap();
    let generation = composition
        .engine()
        .receipt()
        .unwrap()
        .published_generation
        .unwrap();
    let endpoint = composition
        .engine()
        .plugin_state_handles(generation)
        .into_iter()
        .find(|endpoint| endpoint.processor == processor)
        .expect("published active real VST3");
    assert_eq!(
        composition.observer().lifecycle_state(endpoint.handle),
        Some(LifecycleState::Processing)
    );
    FixtureRun {
        app,
        composition,
        entry,
        selected,
        endpoint,
        generation,
        root,
    }
}

fn capture_actual(run: &FixtureRun) -> Vec<u8> {
    run.composition
        .capture_plugin_state(run.generation, run.endpoint)
        .unwrap()
        .0
        .bytes
}

fn rfst(value: f64) -> Vec<u8> {
    let mut blob = b"RFST".to_vec();
    blob.extend_from_slice(&2u32.to_le_bytes());
    blob.extend_from_slice(&value.to_le_bytes());
    let checksum = blob.iter().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(*byte)).wrapping_mul(0x0100_0193)
    });
    blob.extend_from_slice(&checksum.to_le_bytes());
    blob
}

fn preset_blob(layout: PresetLayout, plain: f64) -> Vec<u8> {
    // Independent test ABI oracle: component RFST carries plain gain,
    // distributed controller RFST carries normalized gain (range 0..=2).
    let mut blob = 20u32.to_le_bytes().to_vec();
    blob.extend_from_slice(&rfst(plain));
    match layout {
        PresetLayout::Single => blob.extend_from_slice(&0u32.to_le_bytes()),
        PresetLayout::Distributed => {
            blob.extend_from_slice(&20u32.to_le_bytes());
            blob.extend_from_slice(&rfst(plain / 2.0));
        }
        _ => unreachable!(),
    }
    blob
}

fn assert_original(run: &FixtureRun, before: &[u8], revision: ProjectRevision, history: usize) {
    assert!(run.root.path().join("media").is_dir());
    assert_eq!(capture_actual(run), before);
    assert_eq!(run.app.workspace().session().revision(), revision);
    assert_eq!(
        run.app
            .workspace()
            .session()
            .history_content_provenance()
            .count(),
        history
    );
    assert_eq!(
        run.composition
            .engine()
            .plugin_state_handles(run.generation)[0]
            .handle,
        run.endpoint.handle
    );
}

fn check_preparation(run: &mut FixtureRun, layout: PresetLayout, class: PresetClassId) {
    let revision = run.app.workspace().session().revision();
    let history = run
        .app
        .workspace()
        .session()
        .history_content_provenance()
        .count();
    let old = capture_actual(run);
    let decoded = preset_blob(layout, 0.5);
    assert_ne!(old, decoded);
    let data = encode_v1(&decoded, class, layout).unwrap();
    let preview = run
        .app
        .inspect_selected_vst3_preset(run.selected, &run.entry, layout, data.as_slice())
        .unwrap();
    assert_eq!(preview.component_class_id, class);
    assert_eq!(preview.input_digest, sha256_hex(&data));

    // No live hook in this state: old capture cannot be declared exact.
    assert!(matches!(
        run.app
            .qualify_selected_vst3_preset(run.selected, &run.entry, &preview, data.as_slice()),
        Err(Vst3PresetCandidateError::NotQuiescent)
    ));
    assert_original(run, &old, revision, history);

    // The test is the owner of the manually-pumped driver and does not
    // enter any more callbacks until the whole qualification has returned.
    run.composition
        .observer()
        .host
        .borrow_mut()
        .execute(HostCommand::StopProcessing {
            handle: run.endpoint.handle,
        })
        .unwrap();
    assert_eq!(
        run.composition
            .observer()
            .lifecycle_state(run.endpoint.handle),
        Some(LifecycleState::Activated)
    );
    let stable = capture_actual(run);
    let report = run
        .app
        .qualify_selected_vst3_preset(run.selected, &run.entry, &preview, data.as_slice())
        .unwrap();
    assert_eq!(report.previous_state_digest, sha256_hex(&stable));
    assert_eq!(report.candidate_state_digest, sha256_hex(&decoded));
    assert_eq!(report.preview, preview);
    assert!(report.parameter_count > 0);
    assert_original(run, &stable, revision, history);

    check_refusals(run, &preview, &data, decoded, &stable, revision, history);
}

fn check_refusals(
    run: &mut FixtureRun,
    preview: &Vst3PresetPreview,
    data: &[u8],
    decoded: Vec<u8>,
    stable: &[u8],
    revision: ProjectRevision,
    history: usize,
) {
    let layout = preview.proposed_layout;
    let class = preview.component_class_id;

    // File changed after preview.
    let changed = encode_v1(&preset_blob(layout, 1.5), class, layout).unwrap();
    assert!(matches!(
        run.app
            .qualify_selected_vst3_preset(run.selected, &run.entry, preview, changed.as_slice()),
        Err(Vst3PresetCandidateError::InputChanged)
    ));
    assert_original(run, stable, revision, history);

    // Valid .vstpreset container with corrupt opaque RFST component
    // payload: the actual child must reject, never the original.
    let mut corrupt = decoded;
    corrupt[23] ^= 1;
    let invalid = encode_v1(&corrupt, class, layout).unwrap();
    let invalid_preview = run
        .app
        .inspect_selected_vst3_preset(run.selected, &run.entry, layout, invalid.as_slice())
        .unwrap();
    assert!(matches!(
        run.app.qualify_selected_vst3_preset(
            run.selected,
            &run.entry,
            &invalid_preview,
            invalid.as_slice()
        ),
        Err(Vst3PresetCandidateError::Host(HostError::PluginFailed))
    ));
    assert_original(run, stable, revision, history);

    // Caller-supplied catalog witness cannot substitute another artifact.
    let mut foreign = run.entry.clone();
    foreign.artifact_identity = Some(ruviform_plugin_core::PluginArtifactIdentity::BinarySha256(
        "0".repeat(64),
    ));
    assert!(matches!(
        run.app
            .qualify_selected_vst3_preset(run.selected, &foreign, preview, data),
        Err(Vst3PresetCandidateError::Selection(
            Vst3PresetPreviewError::SelectionMismatch
        ))
    ));
    assert_original(run, stable, revision, history);

    // A structurally valid preset for another CID is not a candidate.
    let foreign_class = PresetClassId([0xCC; 16]);
    let wrong_class = encode_v1(&preset_blob(layout, 0.5), foreign_class, layout).unwrap();
    assert!(matches!(
        run.app.inspect_selected_vst3_preset(
            run.selected,
            &run.entry,
            layout,
            wrong_class.as_slice()
        ),
        Err(Vst3PresetPreviewError::Decode(_))
    ));
    check_stale_or_unregistered(run, preview, data, stable, revision, history);
}

fn check_stale_or_unregistered(
    run: &mut FixtureRun,
    preview: &Vst3PresetPreview,
    data: &[u8],
    stable: &[u8],
    revision: ProjectRevision,
    history: usize,
) {
    // No registered candidate route is an explicit refusal (same rule
    // as the empty L0 route map), not permission to launch a caller path.
    let stored = run
        .app
        .plugin_state_capture
        .as_mut()
        .unwrap()
        .preset_candidate_routes
        .remove(run.entry.descriptor.id)
        .unwrap();
    assert!(matches!(
        run.app
            .qualify_selected_vst3_preset(run.selected, &run.entry, preview, data),
        Err(Vst3PresetCandidateError::NoIsolatedRoute)
    ));
    run.app
        .plugin_state_capture
        .as_mut()
        .unwrap()
        .preset_candidate_routes
        .insert(run.entry.descriptor.id.into(), stored);
    assert_original(run, stable, revision, history);

    // One independent edit invalidates the old preview before its input
    // or candidate can be consumed. No Apply has touched either revision.
    let session = run.app.workspace_mut().session_mut();
    session
        .apply(
            ProjectOp::SetProjectName {
                name: "sv1439-stale".into(),
            },
            revision,
        )
        .unwrap();
    let after_revision = run.app.workspace().session().revision();
    assert!(matches!(
        run.app
            .qualify_selected_vst3_preset(run.selected, &run.entry, preview, data),
        Err(Vst3PresetCandidateError::SelectionChanged)
    ));
    assert_eq!(run.app.workspace().session().revision(), after_revision);
}

#[test]
#[ignore = "requires exact-lock VST3 fixture and RF generic artifact runner receipts"]
fn real_vst3_single_candidate_isolated_and_stale_refused() {
    let mut run = fixture_run("test_stateful_single");
    check_preparation(
        &mut run,
        PresetLayout::Single,
        PresetClassId([
            0x7a, 0x3e, 0x5c, 0x91, 0x2d, 0x4f, 0x8b, 0x36, 0xe9, 0xa1, 0x6c, 0x42, 0xb5, 0xd8,
            0x3f, 0x07,
        ]),
    );
}

#[test]
#[ignore = "requires exact-lock VST3 fixture and RF generic artifact runner receipts"]
fn real_vst3_distributed_candidate_isolated_and_stale_refused() {
    let mut run = fixture_run("test_stateful");
    check_preparation(
        &mut run,
        PresetLayout::Distributed,
        PresetClassId([
            0x8d, 0x2f, 0x6b, 0x94, 0xa1, 0xc5, 0x3e, 0x07, 0xf4, 0xb8, 0x9d, 0x26, 0xc7, 0xe3,
            0x5a, 0x81,
        ]),
    );
}

// Native split callback/multi-owner graph are deliberately not inferred
// from this actual finite manual owner boundary (#1461/#1454).
const PRESET_BLOCK: usize = 256;
const PRESET_LOOKAHEAD: usize = 2;
const PRESET_SPAN: usize = (PRESET_LOOKAHEAD + 4) * PRESET_BLOCK;
const PRESET_SOURCE_FRAMES: usize = 65_536;

fn apply_project(c: &mut synvelis_project::ProjectController, op: ProjectOp) {
    c.apply(Command {
        expected_revision: c.live_revision(),
        op,
    })
    .unwrap();
}

fn add_pcm_track(
    app: &mut SynvelisApp,
    root: &std::path::Path,
    entry: &PluginRegistryEntry,
) -> (ProcessorId, PluginInstanceId) {
    use synvelis_player::{
        fixture::write_fixture,
        import::{ImportRequest, import_local},
    };
    use synvelis_project::{
        ClipExtent, ClipPlacement, ClipPlayback, MediaDuration, MediaTimeValue, PlaybackMapping,
        SourceFrame, SourceRange, TimeAnchor,
    };
    let wav = root.join("source-fixture.wav");
    write_fixture(&wav, 2, 48_000, PRESET_SOURCE_FRAMES).unwrap();
    let controller = app.workspace_mut().session_mut().controller_mut();
    let imported = import_local(
        controller,
        &ImportRequest {
            path: wav,
            staging_root: root.join("staging"),
            media_root: root.join("project/media"),
            resume: None,
        },
    )
    .unwrap();
    apply_project(
        controller,
        ProjectOp::AddTrack {
            name: "preset audio".into(),
        },
    );
    let track = *controller.live().tracks.keys().next_back().unwrap();
    apply_project(controller, ProjectOp::AddTrackStrip { track_id: track });
    apply_project(controller, ProjectOp::AddLane { track_id: track });
    let lane = *controller.live().tracks[&track].lane_ids.last().unwrap();
    let strip = controller.live().routing.strip_of_track(track).unwrap().id;
    let frames = i64::try_from(PRESET_SOURCE_FRAMES).unwrap();
    apply_project(
        controller,
        ProjectOp::AddClip {
            lane_id: lane,
            source_id: imported.commit.source_id,
            placement: ClipPlacement {
                anchor: TimeAnchor::Absolute(MediaTimeValue::new(0, 1, 48_000).unwrap()),
                extent: ClipExtent::Absolute(MediaDuration::new(frames, 1, 48_000).unwrap()),
            },
            playback: ClipPlayback {
                source_region: SourceRange::try_new(
                    SourceFrame::new(0).unwrap(),
                    SourceFrame::new(frames).unwrap(),
                )
                .unwrap(),
                mapping: PlaybackMapping::Natural,
            },
        },
    );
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
    let (&processor, identity) = controller
        .live()
        .plugin_instances
        .instances
        .iter()
        .next()
        .unwrap();
    (processor, identity.id)
}

fn registered_policy(name: &str) -> (PluginRegistryEntry, ProductRoutingReattachPolicy) {
    let (entry, spec) = registered_route(name);
    (entry, routing_policy(spec))
}

fn registered_route(name: &str) -> (PluginRegistryEntry, OutOfProcessSpec) {
    let (artifact, artifact_sha) = artifact_receipt("SYNVELIS_PRESET_VST3_ARTIFACT");
    let (runner, _) = artifact_receipt("SYNVELIS_PRESET_VST3_RUNNER");
    let registry = ExplicitPluginRegistry::load([ExplicitPluginArtifact {
        format: PluginArtifactFormat::Vst3,
        path: artifact.clone(),
    }])
    .unwrap();
    let entry = registry
        .entries()
        .iter()
        .find(|entry| entry.descriptor.name == name)
        .unwrap()
        .clone();
    let launch = L1ArtifactLaunch::new(
        artifact,
        artifact_sha,
        AdapterIdentity::new("vst3").unwrap(),
    );
    let mut spec = L1ArtifactLauncher::new(entry.descriptor, runner.into_os_string(), launch)
        .out_of_process_spec();
    spec.lookahead_blocks = u32::try_from(PRESET_LOOKAHEAD).unwrap();
    (entry, spec)
}

fn routing_policy(spec: OutOfProcessSpec) -> ProductRoutingReattachPolicy {
    ProductRoutingReattachPolicy::new(move || {
        let mut exact_route = dedicated_preset_route(&spec);
        exact_route.isolation = ruviform_plugin_host::OutOfProcessIsolation::Bundled;
        Ok(ProductPluginComposition {
            plugins: vec![],
            out_of_process: vec![ProductOutOfProcessPlugin {
                spec: exact_route,
                params: Vec::new(),
            }],
            boundaries: vec![],
        })
    })
}

fn active_preset_endpoint(app: &SynvelisApp, processor: ProcessorId) -> (u64, PluginStateEndpoint) {
    let engine = app.routing_engine.as_ref().unwrap();
    let receipt = engine.receipt().unwrap();
    let RoutingActivationState::Active {
        project_revision,
        generation,
        ..
    } = receipt.state
    else {
        panic!("actual activation: {receipt:?}");
    };
    assert_eq!(project_revision, app.workspace().session().revision());
    assert_eq!(receipt.observed_active_generation, Some(generation));
    assert_eq!(receipt.published_generation, Some(generation));
    assert!(receipt.frames_observed > 0);
    let endpoints = engine.plugin_state_handles(generation);
    assert_eq!(endpoints.len(), 1);
    assert_eq!(endpoints[0].processor, processor);
    assert_eq!(engine.control_generation(), Some(generation));
    let report = engine.control_report().unwrap();
    assert_eq!(report.controlled_processors, [processor]);
    (generation, endpoints[0])
}

fn preset_render_window(
    app: &SynvelisApp,
    generation: u64,
) -> (PluginStateEndpoint, Rc<RefCell<PluginHost>>, u64) {
    let engine = app.routing_engine.as_ref().unwrap();
    let [endpoint] = engine.plugin_state_handles(generation)[..] else {
        panic!("one real preset attachment required")
    };
    let host = app.plugin_state_capture.as_ref().unwrap().preset_host();
    let initial = host
        .borrow()
        .audio_counters(endpoint.handle)
        .unwrap()
        .submitted_blocks;
    (endpoint, host, initial)
}

fn render_preset_blocks(app: &SynvelisApp) -> [Vec<f32>; 2] {
    let engine = app.routing_engine.as_ref().unwrap();
    let prior = engine.receipt().unwrap();
    let generation = prior.published_generation.unwrap();
    let (endpoint, host, initial) = preset_render_window(app, generation);
    let mut pcm = [Vec::new(), Vec::new()];
    for block in 0..PRESET_LOOKAHEAD + 4 {
        // Deliberately leave the last reply in flight for the save tests.
        await_submit(&host.borrow(), endpoint.handle, initial + block as u64);
        let step = engine.run(1, PumpPolicy::Every(1)).unwrap();
        assert_eq!(step.frames, PRESET_BLOCK as u64);
        if block == 0
            && let RoutingActivationState::Published { generation, .. } = prior.state
        {
            let active = engine.receipt().unwrap();
            assert_eq!(active.observed_active_generation, Some(generation));
            assert_eq!(active.frames_observed, step.frames);
            assert_eq!(
                engine.preset_audio_readiness(generation, endpoint.processor),
                Some(synvelis_player::PresetAudioReadiness::Pending)
            );
            assert!(matches!(
                active.state,
                RoutingActivationState::Active { .. }
            ));
            if let Some(old) = prior.observed_active_generation {
                assert!(engine.plugin_state_handles(old).is_empty());
            }
        }
        if block == PRESET_LOOKAHEAD && initial == 0 {
            assert_first_output(engine.preset_audio_readiness(generation, endpoint.processor));
        }
        for (out, channel) in pcm.iter_mut().zip(step.pcm) {
            out.extend(channel);
        }
    }
    pcm
}

fn assert_first_output(readiness: Option<synvelis_player::PresetAudioReadiness>) {
    let Some(synvelis_player::PresetAudioReadiness::Observed(report)) = readiness else {
        panic!("expected the first due block: {readiness:?}");
    };
    assert_eq!(report.start, (PRESET_LOOKAHEAD * PRESET_BLOCK) as u64);
    assert_eq!(report.frames as usize, PRESET_BLOCK);
    assert_eq!(
        report.provenance,
        ruviform_plugin_host::ProcessOutcomeProvenance::Observed
    );
}

fn drive_new_generation_pcm(app: &SynvelisApp, processor: ProcessorId, gain: f32) -> PluginHandle {
    drive_generation_pcm_at(app, processor, gain, 0)
}

fn drive_generation_pcm_at(
    app: &SynvelisApp,
    processor: ProcessorId,
    gain: f32,
    first: usize,
) -> PluginHandle {
    let pcm = render_preset_blocks(app);
    assert_preset_pcm(&pcm, PRESET_SPAN, first, first, gain);
    active_preset_endpoint(app, processor).1.handle
}

fn assert_preset_pcm(pcm: &[Vec<f32>; 2], frames: usize, first: usize, cursor: usize, gain: f32) {
    for (channel, plane) in pcm.iter().enumerate() {
        assert_eq!(plane.len(), frames);
        for (frame, actual) in plane.iter().enumerate() {
            let expected = (cursor - first + frame)
                .checked_sub(PRESET_LOOKAHEAD * PRESET_BLOCK)
                .map_or(0.0, |source| {
                    synvelis_player::fixture::fixture_sample_f32(channel, first + source) * gain
                });
            assert_eq!(
                actual.to_bits(),
                expected.to_bits(),
                "ch {channel} frame {frame}"
            );
        }
    }
}

// The independent control readback must not race the last block, even
// when a rejection happened before the product queried the host.
fn settle_before_readback(host: &PluginHost, handle: PluginHandle) {
    await_submit(
        host,
        handle,
        host.audio_counters(handle).unwrap().submitted_blocks,
    );
}

// One submit per endpoint per callback and no rejects or loss. Counters
// belong to each handle, including when two instances share a runner.
// The reader handles replies in order. Waiting through N+1 before
// pumping N+2 also fences staging of N, whose counter is bumped before
// its result is enqueued. Only the actual RT report can certify output.
fn await_submit(host: &PluginHost, handle: PluginHandle, expected: u64) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let audio = host.audio_counters(handle).unwrap();
        assert_eq!(audio.submitted_blocks, expected);
        assert_eq!(audio.dropped_submits, 0);
        assert_eq!(audio.results_dropped, 0);
        assert_eq!(audio.child_rejected_completions, 0);
        if audio.completed_blocks == audio.submitted_blocks {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "expected {expected} replies for {handle:?}: {audio:?}"
        );
        std::thread::yield_now();
    }
}

// The reader counts a completion before staging its output. To fence
// staging without another audio call, order a real command behind it
// and wait for the SDK's correlated answer on the same runner.
fn await_staged(host: &mut PluginHost, handle: PluginHandle, expected: u64) {
    use ruviform_plugin_host::{LivenessProbeKind, LivenessProbePoll};
    await_submit(host, handle, expected);
    let probe = host
        .begin_liveness_probe(handle, LivenessProbeKind::CommandIpc)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match probe.poll() {
            LivenessProbePoll::Pending => {
                assert!(
                    Instant::now() < deadline,
                    "reader stalled after submit {expected}"
                );
                std::thread::yield_now();
            }
            LivenessProbePoll::Answered => break,
            other => panic!("reader lost after submit {expected}: {other:?}"),
        }
    }
    await_submit(host, handle, expected);
}

fn stop_at_origin(app: &SynvelisApp) {
    let engine = app.routing_engine.as_ref().unwrap();
    // Seeking these clips pumps one extra physical drain block. Pace it
    // like any other callback, including when render_preset_blocks left
    // the last submit outstanding. Do not consume the App's reports.
    let generation = engine.receipt().unwrap().published_generation.unwrap();
    let (endpoint, host, before) = preset_render_window(app, generation);
    await_submit(&host.borrow(), endpoint.handle, before);
    // This is explicit test-owner manipulation of the manually pumped
    // transport, performed before any attempt/qualification, not inside
    // the transaction or an RT callback.
    let _ = engine.control_drain_observations();
    engine.with_probe_bridge(|bridge| {
        bridge.engine_mut().seek(0);
        bridge.engine_mut().stop();
        assert_eq!(bridge.engine().cursor(), 0);
        assert_eq!(
            bridge.engine().state(),
            synvelis_player::driver::DriverState::Stopped
        );
    });
    await_staged(&mut host.borrow_mut(), endpoint.handle, before + 1);
}

fn saved_ref_digest(app: &SynvelisApp, processor: ProcessorId) -> ContentDigest {
    app.workspace()
        .session()
        .project()
        .plugin_instances
        .instances[&processor]
        .authored_state
        .as_ref()
        .unwrap()
        .digest()
}

// Libtest shares a process across tests with identical labels and layouts.
// Create the directory exclusively before its cleanup guard can run.
fn preset_scratch(label: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(&format!("sv-preset-{label}-"))
        .tempdir_in(synvelis_test_support::test_tmp_dir())
        .unwrap()
}

#[test]
fn same_label_preset_directories_have_independent_lifetimes() {
    let first = preset_scratch("live-Single");
    let sibling = std::thread::spawn(|| preset_scratch("live-Single"))
        .join()
        .unwrap();
    assert_ne!(first.path(), sibling.path());
    let marker = first.path().join("project");
    std::fs::write(&marker, b"live").unwrap();
    let removed = sibling.path().to_owned();
    drop(sibling);
    assert!(!removed.exists());
    assert_eq!(std::fs::read(marker).unwrap(), b"live");
}

fn add_gain_target(app: &mut SynvelisApp, processor: ProcessorId, param_id: u32) {
    use synvelis_project::{
        AutomationTimeScope, ControlOwner, ParamMapping, ParameterRole, TargetCapability, ValueKind,
    };
    apply_project(
        app.workspace_mut().session_mut().controller_mut(),
        ProjectOp::AddParameterTarget {
            name: "Gain".into(),
            owner: ControlOwner::Processor(processor),
            role: ParameterRole::ProcessorParam,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: Some(TargetCapability {
                param_id,
                flags_bits: ruviform_plugin_core::ParamFlags::AUTOMATABLE.bits(),
                min_value: 0.0,
                max_value: 2.0,
                default_value: 1.0,
            }),
            base: 0.5,
        },
    );
}

fn assert_control_bindings(app: &SynvelisApp, count: usize) {
    let route = app.control_route().unwrap();
    let report = route.report().unwrap();
    let receipt = match route {
        crate::control_route::AppControlRoute::Legacy(engine) => engine.receipt(),
        crate::control_route::AppControlRoute::Split(control) => control.receipt(),
    };
    assert_eq!(
        Some(report.generation),
        receipt.unwrap().published_generation
    );
    assert_eq!(report.bound_targets, count);
    assert!(report.unbound.is_empty());
    assert_eq!(report.without_control, [] as [ProcessorId; 0]);
    assert!(report.musical_refresh_errors.is_empty());
    let project = app.workspace().session().project();
    for target in project.control.targets.values() {
        let (synvelis_project::ControlOwner::Processor(id), Some(capability)) =
            (target.owner, &target.capability)
        else {
            continue;
        };
        let binding = route
            .with_dispatch(|dispatch| dispatch.binding(target.id))
            .unwrap()
            .unwrap();
        let owner = &project.plugin_instances.instances[&id];
        assert_eq!(binding.instance_id.get(), owner.id.get());
        assert_eq!(binding.plugin, owner.plugin);
        assert_eq!(binding.graph_generation, report.generation);
        assert_eq!(binding.plugin_param.0, capability.param_id);
    }
}

fn check_adoption(
    app: &SynvelisApp,
    processor: ProcessorId,
    old: Option<PluginHandle>,
    bindings: usize,
    state: &[u8],
    gain: f32,
    first: usize,
) -> PluginHandle {
    let engine = app.routing_engine.as_ref().unwrap();
    let receipt = engine.receipt().unwrap();
    let RoutingActivationState::Published {
        project_revision,
        generation,
    } = receipt.state
    else {
        panic!("before the first callback: {receipt:?}");
    };
    assert_eq!(project_revision, app.workspace().session().revision());
    assert_ne!(receipt.observed_active_generation, Some(generation));
    let [pending] = engine.plugin_state_handles(generation)[..] else {
        panic!("expected one pending attachment");
    };
    assert_eq!(pending.processor, processor);
    assert_control_bindings(app, bindings);
    let tick = engine
        .control_tick(
            app.workspace().session().project(),
            synvelis_project::BeatPoint::new(0, 1).unwrap(),
            ruviform_media_core::MediaTime::new(0, engine.control_frame_base().unwrap()),
        )
        .unwrap();
    assert!(tick.gated && !tick.stale);
    assert_eq!((tick.events, tick.nodes_dispatched), (0, 0));
    let host = app.plugin_state_capture.as_ref().unwrap().preset_host();
    if let Some(old) = old {
        assert_ne!(old, pending.handle);
        let prior_generation = receipt.observed_active_generation.unwrap();
        assert_eq!(engine.plugin_state_handles(prior_generation)[0].handle, old);
        assert!(host.borrow().lifecycle_state(old).is_some());
        let drain = PluginReportDrain::new(Rc::clone(&host));
        let gated = engine.control_drain_reports(&drain).unwrap();
        assert!(gated.inactive_gated && gated.process_outcomes.inactive_gated);
    }
    // Inspect the actual unplayed attachment before it has asynchronous
    // audio in flight. The subsequent Undo/Redo captures the played owner
    // with the production quiescence protocol.
    assert!(matches!(
        host.borrow_mut().execute(HostCommand::SaveState { handle: pending.handle }),
        Ok(HostReply::State { bytes }) if bytes == state
    ));
    let live = drive_generation_pcm_at(app, processor, gain, first);
    assert_eq!(live, pending.handle);
    assert_eq!(active_preset_endpoint(app, processor).0, generation);
    if let Some(old) = old {
        assert_eq!(host.borrow().lifecycle_state(old), None);
    }
    assert_control_bindings(app, bindings);
    live
}

// The Activated owner has no Processing capture to cancel. This reader
// crosses admission and makes the reserved precommit reject deterministically.
struct CancelDuringRead<'a> {
    bytes: &'a [u8],
    cancelled: &'a std::sync::atomic::AtomicBool,
}

impl std::io::Read for CancelDuringRead<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.cancelled
            .store(true, std::sync::atomic::Ordering::Release);
        self.bytes.read(buf)
    }
}

#[path = "preset_candidate_tests/refusal.rs"]
mod refusal;

#[path = "preset_candidate_tests/transport.rs"]
mod transport;

fn bundled_sibling(
    host: &mut PluginHost,
    old: PluginHandle,
    entry: &PluginRegistryEntry,
) -> (PluginHandle, Vec<u8>) {
    use ruviform_plugin_host::RunnerSharing;
    assert_eq!(
        host.runner_sharing(old).unwrap(),
        RunnerSharing::Bundled { co_residents: 0 }
    );
    let HostReply::Instantiated { handle } = host
        .execute(HostCommand::Instantiate {
            plugin_id: entry.descriptor.id.into(),
        })
        .unwrap()
    else {
        panic!("actual bundled sibling");
    };
    host.execute(HostCommand::Initialize { handle }).unwrap();
    for owner in [old, handle] {
        assert_eq!(
            host.runner_sharing(owner).unwrap(),
            RunnerSharing::Bundled { co_residents: 1 }
        );
    }
    let HostReply::State { bytes } = host.execute(HostCommand::SaveState { handle }).unwrap()
    else {
        panic!("sibling state");
    };
    (handle, bytes)
}

#[expect(clippy::too_many_lines)] // one real ABI lifecycle and full product Apply/Undo/Redo/reopen
fn run_preset_transaction(
    name: &str,
    layout: PresetLayout,
    class: PresetClassId,
    initial_processing: bool,
) {
    let (entry, policy) = registered_policy(name);
    let root = preset_scratch(name);
    let scratch = root.path();
    let bundle = scratch.join("project");
    let path = bundle.to_str().unwrap();
    let mut app = SynvelisApp::new(BackendReport::available("test", "sv1440".to_owned()));
    app.project_new(path, Some("preset transaction")).unwrap();
    let (processor, selected) = add_pcm_track(&mut app, scratch, &entry);
    if initial_processing {
        add_gain_target(&mut app, processor, 0);
    }
    let bindings = usize::from(initial_processing);
    compose_product_routing_with_policy(&mut app, Some(bundle.clone()), policy.clone()).unwrap();
    let old = drive_new_generation_pcm(&app, processor, 1.0);
    assert_control_bindings(&app, bindings);
    let (old_generation, endpoint) = active_preset_endpoint(&app, processor);
    assert_eq!(endpoint.handle, old);
    stop_at_origin(&app);

    let original = app.workspace().session().project().clone();
    let revision = app.workspace().session().revision();
    let history = app
        .workspace()
        .session()
        .controller()
        .history_states()
        .count();
    let before = preset_blob(layout, 1.0);
    let after = preset_blob(layout, 0.5);
    let file = encode_v1(&after, class, layout).unwrap();
    let preview = app
        .inspect_selected_vst3_preset(selected, &entry, layout, file.as_slice())
        .unwrap();
    // The real graph has already delivered nonzero PCM. Normal manual
    // Stop leaves ABI Processing; only the old compatibility lane here
    // explicitly creates an Activated test-owner boundary.
    let capture = app.plugin_state_capture.as_ref().unwrap();
    let host = capture.preset_host();
    assert_eq!(
        host.borrow().lifecycle_state(old),
        Some(LifecycleState::Processing)
    );
    let sibling = if initial_processing {
        Some(bundled_sibling(&mut host.borrow_mut(), old, &entry))
    } else {
        host.borrow_mut()
            .execute(HostCommand::StopProcessing { handle: old })
            .unwrap();
        assert_eq!(
            host.borrow().lifecycle_state(old),
            Some(LifecycleState::Activated)
        );
        None
    };
    let expected_old_lifecycle = if initial_processing {
        LifecycleState::Processing
    } else {
        LifecycleState::Activated
    };
    // Explicit cancellation before admission cannot create a history edge
    // or re-label an uncaptured old state. Same input, same actual owner.
    assert!(matches!(
        app.apply_selected_vst3_preset_with_cancel(
            selected,
            &entry,
            &preview,
            file.as_slice(),
            &std::sync::atomic::AtomicBool::new(true)
        ),
        Err(crate::vstpreset::Vst3PresetApplyError::QuiescedCapture(
            ruviform_plugin_host::QuiescedCaptureError::Cancelled
        ))
    ));
    assert_eq!(app.workspace().session().project(), &original);
    assert_eq!(active_preset_endpoint(&app, processor).1.handle, old);
    assert_eq!(
        host.borrow().lifecycle_state(old),
        Some(expected_old_lifecycle)
    );
    assert!(
        matches!(host.borrow_mut().execute(HostCommand::SaveState { handle: old }),
        Ok(HostReply::State { bytes }) if bytes == before)
    );
    // Malformed candidate cannot change the already stable old state or
    // issue a history step. The old actual host remains the same.
    assert!(
        app.apply_selected_vst3_preset(selected, &entry, &preview, b"different input".as_slice())
            .is_err()
    );
    if !initial_processing {
        let engine = app.routing_engine.clone().unwrap();
        let active = engine.receipt();
        let token = engine.control_endpoint_detach_token(processor).unwrap();
        let cancelled = std::sync::atomic::AtomicBool::new(false);
        let result = app.apply_selected_vst3_preset_with_cancel(
            selected,
            &entry,
            &preview,
            CancelDuringRead {
                bytes: &file,
                cancelled: &cancelled,
            },
            &cancelled,
        );
        assert!(
            matches!(&result, Err(crate::vstpreset::Vst3PresetApplyError::Publication(error))
            if error.contains("preset transaction cancelled")),
            "{result:?}"
        );
        assert_eq!(app.workspace().session().project(), &original);
        assert_eq!(engine.receipt(), active);
        assert_eq!(engine.control_endpoint_detach_token(processor), Some(token));
        assert_eq!(
            host.borrow().lifecycle_state(old),
            Some(LifecycleState::Activated)
        );
        assert!(
            matches!(host.borrow_mut().execute(HostCommand::SaveState { handle: old }),
            Ok(HostReply::State { bytes }) if bytes == before)
        );
    }
    assert_eq!(app.workspace().session().revision(), revision);
    assert_eq!(
        app.workspace()
            .session()
            .controller()
            .history_states()
            .count(),
        history
    );
    assert_eq!(active_preset_endpoint(&app, processor).0, old_generation);
    let receipt = app
        .apply_selected_vst3_preset(selected, &entry, &preview, file.as_slice())
        .unwrap();
    assert!(matches!(
        receipt.graph.state,
        RoutingActivationState::Published { .. }
    ));
    assert_eq!(receipt.previous_digest, ContentDigest::sha256(&before));
    assert_eq!(receipt.adopted_digest, ContentDigest::sha256(&after));
    assert_eq!(
        host.borrow().lifecycle_state(old),
        Some(expected_old_lifecycle),
        "precommit must never stop or restore the old owner to create evidence"
    );
    if let Some((sibling, bytes)) = &sibling {
        assert_eq!(
            host.borrow().lifecycle_state(*sibling),
            Some(LifecycleState::Initialized)
        );
        assert!(matches!(
            host.borrow_mut().execute(HostCommand::SaveState { handle: *sibling }),
            Ok(HostReply::State { bytes: actual }) if &actual == bytes
        ));
    }
    assert_eq!(
        app.workspace().session().revision(),
        ProjectRevision(revision.0 + 1)
    );
    assert_eq!(
        app.workspace()
            .session()
            .controller()
            .history_states()
            .count(),
        history + 1
    );
    assert_eq!(saved_ref_digest(&app, processor), receipt.adopted_digest);
    assert_eq!(
        app.workspace()
            .session()
            .controller()
            .retained_preset_state_digests(),
        std::collections::BTreeSet::from([receipt.previous_digest, receipt.adopted_digest])
    );
    // Pending publication is not an active owner for a second adoption.
    assert!(app.op_project_undo().is_err());
    assert_eq!(app.workspace().session().revision(), receipt.revision);
    assert_eq!(
        app.routing_engine.as_ref().unwrap().receipt(),
        Some(receipt.graph.clone())
    );
    let applied = check_adoption(&app, processor, Some(old), bindings, &after, 0.5, 0);

    // Undo and Redo use the real App command paths, not direct
    // ProjectController history manipulation or the old generic rebuild.
    stop_at_origin(&app);
    let undone = app.op_project_undo().unwrap();
    assert_eq!(
        undone["preset_publication"]["digest"],
        receipt.previous_digest.to_string()
    );
    assert_eq!(
        app.workspace().session().revision(),
        ProjectRevision(revision.0 + 2)
    );
    assert_eq!(saved_ref_digest(&app, processor), receipt.previous_digest);
    assert!(app.op_project_redo().is_err());
    let restored = check_adoption(&app, processor, Some(applied), bindings, &before, 1.0, 0);
    stop_at_origin(&app);
    refusal::check_retired_preview(&mut app, &entry, &preview, &file);
    let redone = app.op_project_redo().unwrap();
    assert_eq!(
        redone["preset_publication"]["digest"],
        receipt.adopted_digest.to_string()
    );
    assert_eq!(
        app.workspace().session().revision(),
        ProjectRevision(revision.0 + 3)
    );
    assert_eq!(saved_ref_digest(&app, processor), receipt.adopted_digest);
    assert_eq!(
        app.workspace()
            .session()
            .controller()
            .history_states()
            .count(),
        history + 1
    );
    check_adoption(&app, processor, Some(restored), bindings, &after, 0.5, 0);
    if let Some((sibling, bytes)) = sibling {
        assert_eq!(
            host.borrow().lifecycle_state(sibling),
            Some(LifecycleState::Initialized)
        );
        assert!(matches!(
            host.borrow_mut().execute(HostCommand::SaveState { handle: sibling }),
            Ok(HostReply::State { bytes: actual }) if actual == bytes
        ));
        host.borrow_mut()
            .execute(HostCommand::Destroy { handle: sibling })
            .unwrap();
    }

    app.project_save().unwrap();
    drop(host);
    drop(app);
    let mut reopened =
        SynvelisApp::new(BackendReport::available("test", "sv1440-reopen".to_owned()));
    compose_product_routing_with_policy(&mut reopened, None, policy).unwrap();
    reopened.project_open(path).unwrap();
    assert_eq!(
        saved_ref_digest(&reopened, processor),
        receipt.adopted_digest
    );
    check_adoption(&reopened, processor, None, bindings, &after, 0.5, 0);
}

#[test]
#[ignore = "requires actual same-lock VST3 generic L1 runner and selected stateful_single"]
fn real_vst3_single_preset_transaction_apply_undo_redo_reopen() {
    run_preset_transaction(
        "test_stateful_single",
        PresetLayout::Single,
        PresetClassId([
            0x7a, 0x3e, 0x5c, 0x91, 0x2d, 0x4f, 0x8b, 0x36, 0xe9, 0xa1, 0x6c, 0x42, 0xb5, 0xd8,
            0x3f, 0x07,
        ]),
        false,
    );
}

#[test]
#[ignore = "requires actual same-lock VST3 generic L1 runner and selected stateful distributed"]
fn real_vst3_distributed_preset_transaction_apply_undo_redo_reopen() {
    run_preset_transaction(
        "test_stateful",
        PresetLayout::Distributed,
        PresetClassId([
            0x8d, 0x2f, 0x6b, 0x94, 0xa1, 0xc5, 0x3e, 0x07, 0xf4, 0xb8, 0x9d, 0x26, 0xc7, 0xe3,
            0x5a, 0x81,
        ]),
        false,
    );
}

#[test]
#[ignore = "requires exact v21 generic L1 runner and real stateful_single Bundled proof"]
fn real_vst3_single_processing_preset_transaction_apply_undo_redo_reopen() {
    run_preset_transaction(
        "test_stateful_single",
        PresetLayout::Single,
        PresetClassId([
            0x7a, 0x3e, 0x5c, 0x91, 0x2d, 0x4f, 0x8b, 0x36, 0xe9, 0xa1, 0x6c, 0x42, 0xb5, 0xd8,
            0x3f, 0x07,
        ]),
        true,
    );
}

#[test]
#[ignore = "requires exact v21 generic L1 runner and real stateful Bundled proof"]
fn real_vst3_distributed_processing_preset_transaction_apply_undo_redo_reopen() {
    run_preset_transaction(
        "test_stateful",
        PresetLayout::Distributed,
        PresetClassId([
            0x8d, 0x2f, 0x6b, 0x94, 0xa1, 0xc5, 0x3e, 0x07, 0xf4, 0xb8, 0x9d, 0x26, 0xc7, 0xe3,
            0x5a, 0x81,
        ]),
        true,
    );
}

#[path = "preset_candidate_tests/targeted.rs"]
mod targeted;

#[cfg(target_os = "linux")]
#[path = "preset_candidate_tests/file_exchange.rs"]
mod file_exchange;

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
use synvelis_player::driver::PumpPolicy;
use synvelis_project::{Command, PluginInstanceId, PluginRef, ProjectOp};

struct FixtureRun {
    app: SynvelisApp,
    composition: StatefulRoutingComposition,
    entry: PluginRegistryEntry,
    selected: PluginInstanceId,
    endpoint: PluginStateEndpoint,
    generation: u64,
    root: PathBuf,
}

impl Drop for FixtureRun {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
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

    let root =
        synvelis_test_support::test_tmp_dir().join(format!("sv1439-{name}-{}", std::process::id()));
    std::fs::create_dir_all(root.join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available("test", "sv1439".to_owned()));
    let (processor, selected) = insert_selected(&mut app, &entry);
    let composition = compose_routing_engine_with_state_capture(
        &mut app,
        product_engine_config(root.join("media")),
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

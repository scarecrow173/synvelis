//! Real VST3 authored-state attach with the exact same-lock generic L1
//! runner. Independent RFST and PCM fixtures, never caller-provided state
//! evidence from the product.

use super::*;
use ruviform_plugin_core::{AdapterIdentity, ArtifactSha256, L1ArtifactLaunch};
use ruviform_plugin_host::L1ArtifactLauncher;
use ruviform_plugin_vst3::preset::PresetClassId;
use synvelis_project::{
    ContentDigest,
    plugin_state::{DirectoryPluginStateStore, PluginStateStore},
    preset_state::{PluginPresetStateRef, Vst3PresetStateLayout, Vst3PresetStateTarget},
};

fn receipt(key: &str) -> (PathBuf, ArtifactSha256) {
    let path = PathBuf::from(env::var_os(key).expect(key))
        .canonicalize()
        .unwrap();
    let digest = ArtifactSha256::new(env::var(format!("{key}_SHA256")).unwrap()).unwrap();
    assert_eq!(file_sha256(&path), digest.as_str());
    (path, digest)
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

fn fixture_state(layout: Vst3PresetStateLayout, gain: f64) -> Vec<u8> {
    let mut blob = 20u32.to_le_bytes().to_vec();
    blob.extend_from_slice(&rfst(gain));
    match layout {
        Vst3PresetStateLayout::Single => blob.extend_from_slice(&0u32.to_le_bytes()),
        Vst3PresetStateLayout::Distributed => {
            blob.extend_from_slice(&20u32.to_le_bytes());
            blob.extend_from_slice(&rfst(gain / 2.0));
        }
    }
    blob
}

fn descriptor_for(layout: Vst3PresetStateLayout) -> PluginDescriptor {
    let distributed = descriptor(Format::Vst3);
    match layout {
        Vst3PresetStateLayout::Distributed => distributed,
        Vst3PresetStateLayout::Single => PluginDescriptor {
            id: Box::leak(
                vst3_id(0x7A3E_5C91, 0x2D4F_8B36, 0xE9A1_6C42, 0xB5D8_3F07).into_boxed_str(),
            ),
            name: "test_stateful_single",
            ..distributed
        },
    }
}

fn attach_candidate(
    snapshot: &RenderSnapshot,
    processor: ProcessorId,
    state: PluginPresetStateRef,
) -> RenderSnapshot {
    let mut project = snapshot.project.clone();
    project
        .plugin_instances
        .instances
        .get_mut(&processor)
        .unwrap()
        .authored_state = Some(state);
    project.validate_references().unwrap();
    // Exercise the actual persisted v26 snapshot with no in-memory
    // qualification handle. It must survive save/reopen as opaque ref.
    let watermark = project.id_watermark;
    let mut controller =
        ProjectController::new(project, Box::new(CounterIdGenerator::new(watermark)));
    let mut project_store = synvelis_project::store::InMemoryStore::new();
    controller.save(&mut project_store).unwrap();
    controller.load(&project_store).unwrap();
    RenderSnapshot::freeze(&controller, snapshot.media_root.clone())
}

fn assert_old_state(host: &Rc<RefCell<PluginHost>>, old: PluginHandle, expected: &[u8]) {
    let mut host = host.borrow_mut();
    assert_eq!(host.lifecycle_state(old), Some(LifecycleState::Activated));
    assert_eq!(coordinated_initial_state(&mut host, old), expected);
}

#[expect(clippy::too_many_lines)] // one real ABI owner, state and output lifecycle
fn run_attach(layout: Vst3PresetStateLayout) {
    assert_eq!(env::var("SV1456_RF_REVISION").unwrap(), ruviform_revision());
    let root = Scratch::new(match layout {
        Vst3PresetStateLayout::Single => "preset-prestart-single",
        Vst3PresetStateLayout::Distributed => "preset-prestart-distributed",
    });
    let d = descriptor_for(layout);
    let (runner, _) = receipt("SV1456_VST3_RUNNER");
    let (module, artifact) = receipt("SV1456_VST3_MODULE");
    let (snapshot, processor, source_id, source_digest) =
        project_with_clip_and_processor(&root.0, d);
    let owner = &snapshot.project.plugin_instances.instances[&processor];
    let target = Vst3PresetStateTarget {
        project_id: snapshot.project.project_id,
        processor,
        instance: owner.id,
        plugin: owner.plugin.clone(),
        artifact_digest: format!("sha256:{}", artifact.as_str())
            .parse::<ContentDigest>()
            .unwrap(),
        class_id: PresetClassId::from_native_descriptor_id(d.id).unwrap().0,
        layout,
    };
    let bytes = fixture_state(layout, 0.5);
    let mut store = DirectoryPluginStateStore::create(root.0.join("plugin-state")).unwrap();
    let good = PluginPresetStateRef::stage(&mut store, target.clone(), &bytes).unwrap();
    let mut bad_bytes = bytes.clone();
    bad_bytes[23] ^= 1; // structurally framed but invalid RFST checksum
    let bad = PluginPresetStateRef::stage(&mut store, target, &bad_bytes).unwrap();
    assert_eq!(store.read_blob(&good.digest()).unwrap(), bytes);
    let adopted = attach_candidate(&snapshot, processor, good);
    let refused = attach_candidate(&snapshot, processor, bad);

    let launch = L1ArtifactLaunch::new(
        module,
        artifact.clone(),
        AdapterIdentity::new("vst3").unwrap(),
    );
    let mut spec =
        L1ArtifactLauncher::new(d, runner.into_os_string(), launch).out_of_process_spec();
    // Ordinary route remains Bundled; the new state attachment must
    // instantiate its own Dedicated child using this exact registration.
    spec.lookahead_blocks = LOOKAHEAD_BLOCKS;
    assert_eq!(spec.isolation, OutOfProcessIsolation::Bundled);
    let mut plugin_host = PluginHost::new();
    plugin_host.register_out_of_process(spec).unwrap();
    let HostReply::Instantiated { handle: old } = plugin_host
        .execute(HostCommand::Instantiate {
            plugin_id: d.id.into(),
        })
        .unwrap()
    else {
        panic!("old live fixture");
    };
    plugin_host
        .execute(HostCommand::Initialize { handle: old })
        .unwrap();
    plugin_host
        .execute(HostCommand::Activate {
            handle: old,
            config: ruviform_plugin_core::ProcessConfig::new(
                SampleRate::new(RATE).unwrap(),
                1,
                MAX_BLOCK,
            )
            .unwrap(),
        })
        .unwrap();
    let old_bytes = coordinated_initial_state(&mut plugin_host, old);
    assert_ne!(old_bytes, bytes);

    let frame_base = TimeBase::sample_rate(RATE).unwrap();
    let plan = Arc::new(
        TransportPlanBuilder::<EventKind>::new(frame_base, PlanGeneration::new(1)).build(),
    );
    let digest_plan = Arc::clone(&plan);
    let programs = [OfflineTransportEventProgram { processor, plan }];
    let seen = Rc::new(RefCell::new(0));
    let seen_by_attach = Rc::clone(&seen);
    let bytes_expected = bytes;
    let artifact_for_scope = artifact.as_str().to_owned();
    let mut host = PluginHostProcessors::new(plugin_host).with_offline_attestation_source(
        move |host, handle, req, cfg| {
            assert_ne!(handle, old);
            assert_eq!(
                host.lifecycle_state(handle),
                Some(LifecycleState::Activated)
            );
            let actual = coordinated_initial_state(host, handle);
            assert_eq!(
                actual, bytes_expected,
                "attestation must see restored candidate, not default"
            );
            let HostReply::Provenance { provenance } = host
                .execute(HostCommand::QueryProvenance { handle })
                .unwrap()
            else {
                panic!("actual provenance")
            };
            let ProvenanceField::Value {
                authority: ProvenanceAuthority::HostObserved,
                value: instance,
            } = provenance.instance
            else {
                panic!("actual owner")
            };
            let runtime_digest = full_export_digest(
                req.processor.id,
                source_id,
                &source_digest,
                cfg.frame_base,
                digest_plan.as_ref(),
                TIM04_SPAN,
            );
            *seen_by_attach.borrow_mut() += 1;
            Some(fixture_attestation(
                AttestedFixture {
                    descriptor: d,
                    format: Format::Vst3,
                    span: TIM04_SPAN,
                    proof: Some((
                        "https://github.com/scarecrow173/synvelis/issues/1456",
                        "sv1456-stateful-preset-attach-pcm-v1",
                    )),
                },
                cfg,
                &artifact_for_scope,
                &actual,
                &runtime_digest,
                instance.token,
            ))
        },
    );
    host.set_preset_state_store(Rc::new(store));
    let owner_host = host.host();
    let mut request = export_request(&root.0);
    let hooks = OutputHooks {
        expect_pcm: Some(Box::new(|planes| {
            planes.len() == 2
                && planes.iter().enumerate().all(|(ch, plane)| {
                    plane.len() == OUTPUT_FRAMES
                        && plane.iter().enumerate().all(|(frame, sample)| {
                            sample.to_bits() == (fixture_sample_f32(ch, frame) * 0.5_f32).to_bits()
                        })
                })
        })),
        ..OutputHooks::default()
    };
    let result = export_with_host_and_event_programs(
        &adopted,
        &request,
        &programs,
        hooks,
        &ExportJob::new(),
        &mut host,
    );
    let ExportOutcome::Completed { receipt } = result else {
        panic!("verified pre-start preset PCM: {result:?}")
    };
    assert!(receipt.verified.reopened);
    assert!(receipt.verified.pcm_checked);
    assert_eq!(receipt.render.frames_emitted, OUTPUT_FRAMES as u64);
    assert_eq!(*seen.borrow(), 1);
    let last_good = fs::read(&request.destination).unwrap();
    assert_old_state(&owner_host, old, &old_bytes);

    request.replace_existing = true;
    let failed = export_with_host_and_event_programs(
        &refused,
        &request,
        &programs,
        OutputHooks::default(),
        &ExportJob::new(),
        &mut host,
    );
    assert!(
        matches!(
            failed,
            ExportOutcome::Failed {
                stage: synvelis_render::job::ExportStage::Preflight,
                error: synvelis_render::error::ExportError::Preflight(
                    synvelis_render::error::PreflightError::RoutingLowering { .. }
                ),
            }
        ),
        "{failed:?}"
    );
    // The callback supplying trusted attestation was never called on
    // the rejected state. The old instance and last-good output survive.
    assert_eq!(*seen.borrow(), 1);
    assert_eq!(fs::read(&request.destination).unwrap(), last_good);
    assert_old_state(&owner_host, old, &old_bytes);
    let mut owner_host = owner_host.borrow_mut();
    owner_host
        .execute(HostCommand::Deactivate { handle: old })
        .unwrap();
    owner_host
        .execute(HostCommand::Destroy { handle: old })
        .unwrap();
}

#[test]
#[ignore = "requires exact current-lock generic VST3 runner and real stateful_single fixture"]
fn authored_preset_ref_prestart_single_keeps_old_state() {
    run_attach(Vst3PresetStateLayout::Single);
}

#[test]
#[ignore = "requires exact current-lock generic VST3 runner and real stateful distributed fixture"]
fn authored_preset_ref_prestart_distributed_keeps_old_state() {
    run_attach(Vst3PresetStateLayout::Distributed);
}

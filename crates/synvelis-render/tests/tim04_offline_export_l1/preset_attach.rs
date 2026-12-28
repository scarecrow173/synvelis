//! Real VST3 authored-state attach with the exact same-lock generic L1
//! runner. Independent RFST and PCM fixtures, never caller-provided state
//! evidence from the product.

use super::*;
#[path = "preset_attach/dynamic_parameters.rs"]
mod dynamic_parameters;
use ruviform_plugin_core::{AdapterIdentity, ArtifactSha256, L1ArtifactLaunch};
use ruviform_plugin_host::{HostError, L1ArtifactLauncher};
use ruviform_plugin_vst3::preset::PresetClassId;
use synvelis_player::{ProcessorConnectError, host::PresetStateConnectError};
use synvelis_project::{
    ContentDigest, RoutingFault,
    plugin_state::{DirectoryPluginStateStore, PluginStateStore},
    preset_state::{PluginPresetStateRef, Vst3PresetStateLayout, Vst3PresetStateTarget},
};
use synvelis_test_support::vst3_restore::{RestoreFault, RestoreGate};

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

// These references all survive the real Project envelope; owner identity
// alone does not certify the actual artifact, framing, or trusted CAS.
fn refused_snapshots(
    root: &Path,
    snapshot: &RenderSnapshot,
    processor: ProcessorId,
    store: &mut DirectoryPluginStateStore,
    target: Vst3PresetStateTarget,
    bytes: &[u8],
) -> Vec<RenderSnapshot> {
    let mut bad_bytes = bytes.to_vec();
    bad_bytes[23] ^= 1; // structurally framed but invalid RFST checksum
    let bad_restore = PluginPresetStateRef::stage(store, target.clone(), &bad_bytes).unwrap();

    let mut wrong_artifact = target.clone();
    wrong_artifact.artifact_digest = ContentDigest::sha256(b"not the registered VST3 artifact");
    let wrong_artifact = PluginPresetStateRef::stage(store, wrong_artifact, bytes).unwrap();

    let mut wrong_class = target.clone();
    wrong_class.class_id[0] ^= 1;
    let wrong_class = PluginPresetStateRef::stage(store, wrong_class, bytes).unwrap();

    // Valid content and target, but the reference belongs to another
    // storage root. The current trusted store must not look it up there.
    let other_bytes = fixture_state(target.layout, 0.25);
    let mut other_store = DirectoryPluginStateStore::create(root.join("foreign-store")).unwrap();
    let unavailable =
        PluginPresetStateRef::stage(&mut other_store, target.clone(), &other_bytes).unwrap();
    assert!(store.read_blob(&unavailable.digest()).is_err());

    // Equally sized but corrupted CAS bytes at the correct content address.
    let mut corrupt_bytes = fixture_state(target.layout, 0.75);
    let corrupt = PluginPresetStateRef::stage(store, target, &corrupt_bytes).unwrap();
    let digest = corrupt.digest().to_string();
    corrupt_bytes[23] ^= 1;
    fs::write(
        root.join("plugin-state/blobs")
            .join(digest.strip_prefix("sha256:").unwrap()),
        &corrupt_bytes,
    )
    .unwrap();
    assert_eq!(store.read_blob(&corrupt.digest()).unwrap(), corrupt_bytes);

    [
        bad_restore,
        wrong_artifact,
        wrong_class,
        unavailable,
        corrupt,
    ]
    .into_iter()
    .map(|candidate| attach_candidate(snapshot, processor, candidate))
    .collect()
}

fn assert_old_state(host: &Rc<RefCell<PluginHost>>, old: PluginHandle, expected: &[u8]) {
    let mut host = host.borrow_mut();
    assert_eq!(host.lifecycle_state(old), Some(LifecycleState::Activated));
    assert!(
        matches!(host.execute(HostCommand::SaveState { handle: old }), Ok(HostReply::State { bytes }) if bytes == expected)
    );
}

// A Single component has no declaration of Agreed capture. Do not
// manufacture OfflineRenderAttestation::Verified to make export pass:
// exercise the actual supported Realtime graph and independently show
// that state restoration alone does not authorize Strict offline output.
#[expect(clippy::too_many_arguments, clippy::too_many_lines)] // one actual fixture, graph and old-state lifecycle
fn run_single_realtime(
    root: &Path,
    adopted: &RenderSnapshot,
    refused: &[RenderSnapshot],
    processor: ProcessorId,
    source_id: SourceId,
    plugin_host: PluginHost,
    store: DirectoryPluginStateStore,
    old: PluginHandle,
    old_bytes: &[u8],
    expected_bytes: &[u8],
) {
    use synvelis_player::{
        driver::PumpPolicy,
        resolver,
        routing_engine::{RoutingDeps, RoutingEngine, RoutingPrepare},
    };
    use synvelis_project::{
        BuildBudget, BuildMode, RoutingActivationState, RoutingBuildRequestId,
        RoutingCompileRequest, RoutingFault, RuntimeClockEpochRef, RuntimeInstanceId,
    };
    const BLOCK: usize = 256;
    const LOOKAHEAD: usize = 2;
    let mut host = PluginHostProcessors::new(plugin_host);
    host.set_preset_state_store(Rc::new(store));
    let owner_host = host.host();
    assert_old_state(&owner_host, old, old_bytes);

    let request = export_request(root);
    let refused_offline = export_with_host_and_event_programs(
        adopted,
        &request,
        &[],
        OutputHooks::default(),
        &ExportJob::new(),
        &mut host,
    );
    assert!(
        matches!(
            refused_offline,
            ExportOutcome::Failed {
                stage: synvelis_render::job::ExportStage::Preflight,
                error: synvelis_render::error::ExportError::Preflight(
                    synvelis_render::error::PreflightError::RoutingLowering {
                        fault: RoutingFault::OfflineCapabilityMismatch,
                        ..
                    },
                ),
            },
        ),
        "{refused_offline:?}"
    );
    assert!(!request.destination.exists());
    assert_old_state(&owner_host, old, old_bytes);

    let config = EngineConfig {
        sample_rate: RATE,
        channels: 2,
        block_frames: BLOCK,
    };
    let prefetch = ruviform_media_reader::PrefetchConfig {
        block_frames: BLOCK,
        block_count: 8,
        channels: 2,
        sample_rate: RATE,
    };
    let canonical_of = |_: SourceId| Some(offline_format());
    let deps = |snapshot: &RenderSnapshot| RoutingDeps {
        canonical_of: &canonical_of,
        clips: vec![
            resolver::prepare(
                &snapshot.project,
                source_id,
                &snapshot.media_root,
                &prefetch,
            )
            .unwrap(),
        ],
        inputs: Vec::new(),
        engine_config_generation: 1,
        source_format_generation: 1,
    };
    let request = |id, snapshot: &RenderSnapshot| RoutingCompileRequest {
        request_id: RoutingBuildRequestId(id),
        expected_project_revision: snapshot.ids.live_revision,
        mode: BuildMode::Realtime,
        resource_budget: BuildBudget {
            max_nodes: 4_096,
            max_connections: 16_384,
            max_frames: 512,
        },
        runtime_instance: RuntimeInstanceId(1),
        device_clock_epoch: RuntimeClockEpochRef(1),
    };
    let mut engine = RoutingEngine::new(config, RuntimeInstanceId(1), RuntimeClockEpochRef(1));
    engine.set_processor_host(Box::new(host));
    let RoutingPrepare::Built(prepared) = engine
        .prepare(
            &request(1, adopted),
            &adopted.project,
            adopted.ids.live_revision,
            deps(adopted),
        )
        .unwrap()
    else {
        panic!("fresh candidate")
    };
    let receipt = engine
        .publish(*prepared, &adopted.project, adopted.ids.live_revision)
        .unwrap();
    let generation = receipt.published_generation.unwrap();
    let mut pcm = [Vec::new(), Vec::new()];
    for _ in 0..LOOKAHEAD + 4 {
        std::thread::sleep(Duration::from_millis(20));
        let block = engine.run(1, PumpPolicy::Every(1)).unwrap();
        for (out, samples) in pcm.iter_mut().zip(block.pcm) {
            out.extend(samples);
        }
    }
    assert!(
        matches!(engine.receipt().unwrap().state, RoutingActivationState::Active { generation: g, .. } if g == generation)
    );
    let endpoints = engine.plugin_state_handles(generation);
    let [endpoint] = endpoints.as_slice() else {
        panic!("sole stateful endpoint")
    };
    let handle = endpoint.handle;
    assert_eq!(endpoint.processor, processor);
    assert_ne!(handle, old);
    assert!(
        matches!(owner_host.borrow_mut().execute(HostCommand::SaveState { handle }),
        Ok(HostReply::State { bytes }) if bytes == expected_bytes)
    );
    for (channel, plane) in pcm.iter().enumerate() {
        assert_eq!(plane.len(), (LOOKAHEAD + 4) * BLOCK);
        for (index, actual) in plane.iter().enumerate() {
            let expected = index
                .checked_sub(LOOKAHEAD * BLOCK)
                .map_or(0.0, |frame| fixture_sample_f32(channel, frame) * 0.5);
            assert_eq!(
                actual.to_bits(),
                expected.to_bits(),
                "channel {channel} frame {index}"
            );
        }
    }
    for (attempt, refused) in (2_u64..).zip(refused) {
        assert!(matches!(
            engine.prepare(
                &request(attempt, refused),
                &refused.project,
                refused.ids.live_revision,
                deps(refused)
            ),
            Err(RoutingFault::PluginUnavailable)
        ));
        assert_eq!(engine.rt_status().active_generation, generation);
        assert_eq!(engine.plugin_state_handles(generation)[0].handle, handle);
        assert_old_state(&owner_host, old, old_bytes);
    }
    std::thread::sleep(Duration::from_millis(20));
    let continued = engine.run(1, PumpPolicy::Every(1)).unwrap();
    for (channel, plane) in continued.pcm.iter().enumerate() {
        assert_eq!(plane.len(), BLOCK);
        for (i, actual) in plane.iter().enumerate() {
            assert_eq!(
                actual.to_bits(),
                (fixture_sample_f32(channel, 4 * BLOCK + i) * 0.5).to_bits()
            );
        }
    }
    drop(engine);
    let mut owner = owner_host.borrow_mut();
    owner
        .execute(HostCommand::Deactivate { handle: old })
        .unwrap();
    owner.execute(HostCommand::Destroy { handle: old }).unwrap();
}

#[expect(clippy::too_many_lines)] // one real ABI owner, state and output lifecycle
fn run_attach(layout: Vst3PresetStateLayout, fault: Option<(&RestoreGate, RestoreFault)>) {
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
    let refused = refused_snapshots(&root.0, &snapshot, processor, &mut store, target, &bytes);
    assert_eq!(store.read_blob(&good.digest()).unwrap(), bytes);
    let adopted = attach_candidate(&snapshot, processor, good);

    let launch = L1ArtifactLaunch::new(
        module,
        artifact.clone(),
        AdapterIdentity::new("vst3").unwrap(),
    );
    let mut spec =
        L1ArtifactLauncher::new(d, runner.into_os_string(), launch).out_of_process_spec();
    if let Some((_, fault)) = fault {
        spec.command_timeout = fault.command_timeout();
    }
    // Ordinary route remains Bundled; the new state attachment must
    // instantiate its own Dedicated child using this exact registration.
    spec.lookahead_blocks = match layout {
        Vst3PresetStateLayout::Single => 2,
        Vst3PresetStateLayout::Distributed => LOOKAHEAD_BLOCKS,
    };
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
    let old_bytes = match layout {
        Vst3PresetStateLayout::Distributed => coordinated_initial_state(&mut plugin_host, old),
        Vst3PresetStateLayout::Single => {
            // The Single fixture supports byte state, but explicitly
            // does NOT declare the stronger coordinated capture contract.
            assert!(matches!(
                plugin_host.execute(HostCommand::BeginStateCapture { handle: old }),
                Err(ruviform_plugin_host::HostError::Unsupported)
            ));
            let HostReply::CapturedState { outcome } = plugin_host
                .execute(HostCommand::CaptureState {
                    handle: old,
                    mode: StateCaptureMode::AdHoc,
                })
                .unwrap()
            else {
                panic!("stable host-boundary capture")
            };
            assert!(matches!(
                outcome.provenance,
                StateCaptureProvenance::HostStableBoundary {
                    lifecycle: LifecycleState::Activated
                }
            ));
            outcome.bytes
        }
    };
    assert_ne!(old_bytes, bytes);
    if layout == Vst3PresetStateLayout::Single {
        run_single_realtime(
            &root.0,
            &adopted,
            &refused,
            processor,
            source_id,
            plugin_host,
            store,
            old,
            &old_bytes,
            &bytes,
        );
        return;
    }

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
    let mut reject = |refused: &RenderSnapshot| {
        let failed = export_with_host_and_event_programs(
            refused,
            &request,
            &programs,
            OutputHooks::default(),
            &ExportJob::new(),
            &mut host,
        );
        let ExportOutcome::Failed {
            stage: synvelis_render::job::ExportStage::Preflight,
            error:
                synvelis_render::error::ExportError::Preflight(
                    synvelis_render::error::PreflightError::RoutingLowering {
                        fault: RoutingFault::PluginUnavailable,
                        detail,
                    },
                ),
        } = failed
        else {
            panic!("expected pre-start refusal, got {failed:?}");
        };
        // The callback supplying trusted attestation was never called on
        // the rejected state. The old instance and last-good output survive.
        assert_eq!(*seen.borrow(), 1);
        assert_eq!(fs::read(&request.destination).unwrap(), last_good);
        assert_old_state(&owner_host, old, &old_bytes);
        detail
    };
    if let Some((gate, fault)) = fault {
        gate.block_after_restore();
        let detail = reject(&adopted);
        gate.release_after_fault();
        let error = match fault {
            RestoreFault::Crash => HostError::Ipc,
            RestoreFault::Timeout => HostError::CommandTimeout,
        };
        let expected = ProcessorConnectError::PresetState(PresetStateConnectError::Host(error));
        assert_eq!(detail, format!("{expected:?}"));
    } else {
        for invalid in &refused {
            reject(invalid);
        }
    }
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
    run_attach(Vst3PresetStateLayout::Single, None);
}

#[test]
#[ignore = "requires exact current-lock generic VST3 runner and real stateful distributed fixture"]
fn authored_preset_ref_prestart_distributed_keeps_old_state() {
    run_attach(Vst3PresetStateLayout::Distributed, None);
}

#[cfg(any(windows, target_os = "linux"))]
#[test]
#[ignore = "requires same-lock generic VST3 runner and test_stateful restore barrier"]
fn prestart_restore_crash_preserves_verified_output() {
    RestoreGate::run(|gate| {
        run_attach(
            Vst3PresetStateLayout::Distributed,
            Some((gate, RestoreFault::Crash)),
        );
    });
}

#[cfg(any(windows, target_os = "linux"))]
#[test]
#[ignore = "requires same-lock generic VST3 runner and test_stateful restore barrier"]
fn prestart_restore_timeout_preserves_verified_output() {
    RestoreGate::run(|gate| {
        run_attach(
            Vst3PresetStateLayout::Distributed,
            Some((gate, RestoreFault::Timeout)),
        );
    });
}

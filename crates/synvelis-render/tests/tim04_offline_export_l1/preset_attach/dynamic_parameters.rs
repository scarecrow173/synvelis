//! Same-lock VST3 candidate with an independently observed state hook
//! and parameter-enumeration boundary. No runtime fault mode or mock host.

use super::*;
use ruviform_plugin_core::{ParameterEnumerationStatus, ParameterSnapshot};
use ruviform_plugin_host::{HostError, ReportDrain};
use synvelis_player::{
    ProcessorConnectError, ProcessorConnection, ProcessorHost,
    driver::PumpPolicy,
    host::{PluginParameterSnapshotEndpoint, PresetStateConnectError},
    process_boundary::BoundarySessionSpec,
    resolver,
    routing_engine::{RoutingDeps, RoutingEngine, RoutingPrepare},
};
use synvelis_project::{
    BuildBudget, BuildMode, RoutingActivationState, RoutingBuildRequestId, RoutingCompileRequest,
    RoutingFault, RuntimeClockEpochRef, RuntimeInstanceId,
};

const BLOCK: usize = 256;
const LOOKAHEAD: usize = 2;
const SAME: [u8; 7] = *b"RFDP\x02\x01\x00";
const CHANGED: [u8; 7] = *b"RFDP\x02\x02\x00";
const UNAVAILABLE: [u8; 7] = *b"RFDP\x02\x02\x01";

fn dynamic_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: Box::leak(vst3_id(0x3270_B3E5, 0x9580_4814, 0xAB39_4234, 0xCF07_8D0C).into_boxed_str()),
        name: "test_dynamic_params",
        ..descriptor(Format::Vst3)
    }
}

fn single_blob(payload: [u8; 7]) -> Vec<u8> {
    let mut blob = 7_u32.to_le_bytes().to_vec();
    blob.extend_from_slice(&payload);
    blob.extend_from_slice(&0_u32.to_le_bytes());
    blob
}

fn registered_dynamic() -> (PluginHost, PluginDescriptor, ArtifactSha256) {
    assert_eq!(env::var("SV1456_RF_REVISION").unwrap(), ruviform_revision());
    let d = dynamic_descriptor();
    let (runner, _) = receipt("SV1456_VST3_RUNNER");
    let (module, artifact) = receipt("SV1456_VST3_MODULE");
    let launch = L1ArtifactLaunch::new(
        module,
        artifact.clone(),
        AdapterIdentity::new("vst3").unwrap(),
    );
    let mut spec =
        L1ArtifactLauncher::new(d, runner.into_os_string(), launch).out_of_process_spec();
    spec.lookahead_blocks = u32::try_from(LOOKAHEAD).unwrap();
    assert_eq!(spec.isolation, OutOfProcessIsolation::Bundled);
    let mut host = PluginHost::new();
    host.register_out_of_process(spec).unwrap();
    (host, d, artifact)
}

fn current(host: &mut PluginHost, handle: PluginHandle) -> ParameterSnapshot {
    let HostReply::ParameterSnapshot {
        status: ParameterEnumerationStatus::Current(snapshot),
    } = host
        .execute(HostCommand::GetParameterSnapshot { handle })
        .unwrap()
    else {
        panic!("expected actual Current registry");
    };
    snapshot
}

fn assert_ids(snapshot: &ParameterSnapshot, ids: &[u32]) {
    assert_eq!(
        snapshot
            .params()
            .iter()
            .map(|row| row.id.0)
            .collect::<Vec<_>>(),
        ids
    );
}

// Establish the precise actual ABI hook outcome independently: the
// unavailable condition is NOT a RestoreState error or a child death.
#[test]
#[ignore = "requires exact current-lock generic VST3 runner and dynamic state component"]
fn activated_dynamic_fixture_reports_success_before_catalog_change_or_unavailability() {
    let (mut host, d, _) = registered_dynamic();
    for payload in [SAME, CHANGED, UNAVAILABLE] {
        let HostReply::Instantiated { handle } = host.instantiate_dedicated(d.id).unwrap() else {
            panic!("dedicated actual candidate")
        };
        host.execute(HostCommand::Initialize { handle }).unwrap();
        host.execute(HostCommand::Activate {
            handle,
            config: ruviform_plugin_core::ProcessConfig::new(
                SampleRate::new(RATE).unwrap(),
                1,
                u32::try_from(BLOCK).unwrap(),
            )
            .unwrap(),
        })
        .unwrap();
        assert_ids(&current(&mut host, handle), &[0, 1]);
        assert_eq!(
            host.execute(HostCommand::RestoreState {
                handle,
                bytes: single_blob(payload)
            }),
            Ok(HostReply::Ok)
        );
        assert_eq!(
            host.execute(HostCommand::SaveState { handle }),
            Ok(HostReply::State {
                bytes: single_blob(payload),
            })
        );
        assert_eq!(
            host.lifecycle_state(handle),
            Some(LifecycleState::Activated)
        );
        let mut notices = Vec::new();
        assert_eq!(
            host.drain_param_notices(handle, &mut notices),
            Ok(ReportDrain::Drained)
        );
        let enumeration = host.execute(HostCommand::ReenumerateParameters { handle });
        if payload == UNAVAILABLE {
            assert_eq!(enumeration, Err(HostError::PluginFailed));
        } else {
            let Ok(HostReply::ParameterSnapshot {
                status: ParameterEnumerationStatus::Current(snapshot),
            }) = enumeration
            else {
                panic!("successful authoritative enumeration")
            };
            assert_ids(&snapshot, if payload == SAME { &[0, 1] } else { &[0, 2] });
        }
        host.execute(HostCommand::Deactivate { handle }).unwrap();
        host.execute(HostCommand::Destroy { handle }).unwrap();
    }
}

// Delegate the actual production connection unchanged; only capture its
// typed failure before RoutingEngine deliberately maps it to RoutingFault.
struct ObservedHost {
    inner: PluginHostProcessors,
    errors: Rc<RefCell<Vec<ProcessorConnectError>>>,
}

impl ProcessorHost for ObservedHost {
    fn connect(
        &mut self,
        request: ProcessorConnectRequest,
    ) -> Result<ProcessorConnection, ProcessorConnectError> {
        self.inner.connect(request)
    }

    fn connect_with_preset_state(
        &mut self,
        request: ProcessorConnectRequest,
        state: Option<&PluginPresetStateRef>,
    ) -> Result<ProcessorConnection, ProcessorConnectError> {
        let result = self.inner.connect_with_preset_state(request, state);
        if let Err(error) = &result {
            self.errors.borrow_mut().push(*error);
        }
        result
    }

    fn parameter_snapshot_endpoint(
        &self,
        handle: PluginHandle,
    ) -> Option<PluginParameterSnapshotEndpoint> {
        self.inner.parameter_snapshot_endpoint(handle)
    }

    fn boundary_attach(&self, request: &ProcessorConnectRequest) -> Option<BoundarySessionSpec> {
        self.inner.boundary_attach(request)
    }

    fn capability_generation(&self) -> u64 {
        self.inner.capability_generation()
    }

    fn live_input_registry(&self) -> Option<synvelis_player::LiveMidiInputRegistry> {
        ProcessorHost::live_input_registry(&self.inner)
    }
}

fn actual_block(engine: &mut RoutingEngine, index: usize) {
    std::thread::sleep(Duration::from_millis(20));
    let block = engine.run(1, PumpPolicy::Every(1)).unwrap();
    assert_eq!(block.pcm.len(), 2);
    for (channel, plane) in block.pcm.iter().enumerate() {
        assert_eq!(plane.len(), BLOCK);
        for (i, actual) in plane.iter().enumerate() {
            let expected = index
                .checked_sub(LOOKAHEAD)
                .map_or(0.0, |frame| fixture_sample_f32(channel, frame * BLOCK + i));
            assert_eq!(
                actual.to_bits(),
                expected.to_bits(),
                "ch {channel} block {index} frame {i}"
            );
        }
    }
}

#[test]
#[ignore = "requires exact current-lock generic VST3 runner and dynamic state component"]
#[expect(clippy::too_many_lines)] // One actual graph generation, two failed prospective builds and continuous PCM.
fn authored_prestart_dynamic_parameters_refuse_before_publish_and_keep_old_pcm() {
    let (plugin_host, d, artifact) = registered_dynamic();
    let root = Scratch::new("preset-prestart-dynamic-params");
    let (snapshot, processor, source_id, _) = project_with_clip_and_processor(&root.0, d);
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
        layout: Vst3PresetStateLayout::Single,
    };
    let mut store = DirectoryPluginStateStore::create(root.0.join("plugin-state")).unwrap();
    let adopted = attach_candidate(
        &snapshot,
        processor,
        PluginPresetStateRef::stage(&mut store, target.clone(), &single_blob(SAME)).unwrap(),
    );
    let refused = [CHANGED, UNAVAILABLE].map(|payload| {
        attach_candidate(
            &snapshot,
            processor,
            PluginPresetStateRef::stage(&mut store, target.clone(), &single_blob(payload)).unwrap(),
        )
    });
    let mut host = PluginHostProcessors::new(plugin_host);
    host.set_preset_state_store(Rc::new(store));
    let old_host = host.host();
    let errors = Rc::new(RefCell::new(Vec::new()));
    let mut engine = RoutingEngine::new(
        EngineConfig {
            sample_rate: RATE,
            channels: 2,
            block_frames: BLOCK,
        },
        RuntimeInstanceId(1),
        RuntimeClockEpochRef(1),
    );
    engine.set_processor_host(Box::new(ObservedHost {
        inner: host,
        errors: Rc::clone(&errors),
    }));
    let prefetch = ruviform_media_reader::PrefetchConfig {
        block_frames: BLOCK,
        block_count: 8,
        channels: 2,
        sample_rate: RATE,
    };
    let canonical_of = |_: SourceId| Some(offline_format());
    let deps = |view: &RenderSnapshot| RoutingDeps {
        canonical_of: &canonical_of,
        clips: vec![
            resolver::prepare(&view.project, source_id, &view.media_root, &prefetch).unwrap(),
        ],
        inputs: Vec::new(),
        engine_config_generation: 1,
        source_format_generation: 1,
    };
    let request = |id, view: &RenderSnapshot| RoutingCompileRequest {
        request_id: RoutingBuildRequestId(id),
        expected_project_revision: view.ids.live_revision,
        mode: BuildMode::Realtime,
        resource_budget: BuildBudget {
            max_nodes: 4_096,
            max_connections: 16_384,
            max_frames: 512,
        },
        runtime_instance: RuntimeInstanceId(1),
        device_clock_epoch: RuntimeClockEpochRef(1),
    };
    let RoutingPrepare::Built(prepared) = engine
        .prepare(
            &request(1, &adopted),
            &adopted.project,
            adopted.ids.live_revision,
            deps(&adopted),
        )
        .unwrap()
    else {
        panic!("actual state restore with unchanged catalog")
    };
    let receipt = engine
        .publish(*prepared, &adopted.project, adopted.ids.live_revision)
        .unwrap();
    let generation = receipt.published_generation.unwrap();
    for index in 0..LOOKAHEAD + 4 {
        actual_block(&mut engine, index);
    }
    assert!(matches!(engine.receipt().unwrap().state,
        RoutingActivationState::Active { generation: g, .. } if g == generation));
    let old = engine.plugin_state_handles(generation)[0].handle;
    let source_map = engine.source_map().unwrap().clone();
    let old_catalog = current(&mut old_host.borrow_mut(), old);
    assert_ids(&old_catalog, &[0, 1]);
    for (attempt, view) in refused.iter().enumerate() {
        assert!(matches!(
            engine.prepare(
                &request(u64::try_from(attempt).unwrap() + 2, view),
                &view.project,
                view.ids.live_revision,
                deps(view),
            ),
            Err(RoutingFault::PluginUnavailable)
        ));
        assert_eq!(engine.rt_status().active_generation, generation);
        assert_eq!(engine.source_map(), Some(&source_map));
        assert_eq!(engine.plugin_state_handles(generation)[0].handle, old);
        assert_eq!(
            engine.receipt().unwrap().last_good_generation,
            Some(generation)
        );
        {
            let mut host = old_host.borrow_mut();
            assert_eq!(host.lifecycle_state(old), Some(LifecycleState::Processing));
            assert_eq!(
                host.execute(HostCommand::SaveState { handle: old }),
                Ok(HostReply::State {
                    bytes: single_blob(SAME),
                })
            );
            assert_eq!(current(&mut host, old), old_catalog);
        }
        actual_block(&mut engine, LOOKAHEAD + 4 + attempt);
    }
    assert_eq!(
        *errors.borrow(),
        [
            ProcessorConnectError::PresetState(PresetStateConnectError::ParametersChanged),
            ProcessorConnectError::PresetState(PresetStateConnectError::ParametersUnavailable),
        ]
    );
}

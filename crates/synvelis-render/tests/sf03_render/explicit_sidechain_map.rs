//! A same-layout sidechain map must reach the actual key input, not
//! the processor's main input or a second dry output. The static test
//! processor is deterministic; this is not an external plug-in ABI claim.

use super::*;
use synvelis_player::{StaticProcessorHost, fixture::fixture_sample_f32};
use synvelis_project::{
    ConnectionKind, ConnectionRef, ControlOwner, ExplicitChannelMap, ExplicitConversionPolicy,
    MappingResolution, ParameterRole, PluginRef, PortRef, ProcessorBinding, ProcessorId,
    RoutingConnectionId, RoutingEdit, RoutingEditIntent, SemanticPortId, StripRef,
    TempConnectionId,
};

const CLIP_FRAMES: usize = 256;
const OUTPUT_FRAMES: usize = 512;
const KEY_OFFSET: usize = 31;

// The fixture exposes two distinct input ports. Copying the main input
// alone, swapping both inputs, or mixing the key as a second dry route
// cannot match the independent sample oracle.
struct KeyBlend;

impl GraphProcessor for KeyBlend {
    fn offline_support(&self) -> OfflineRenderSupport {
        OfflineRenderSupport::Verified
    }

    fn process(&mut self, io: &mut NodeIo<'_>, _ctx: &RtContext) {
        let frames = io.frames();
        let main = io.input(0);
        let key = io.input(1);
        let mut output = io.output(0);
        for channel in 0..2 {
            let main = main
                .as_ref()
                .and_then(|input| input.channel(channel))
                .unwrap_or(&[]);
            let key = key
                .as_ref()
                .and_then(|input| input.channel(channel))
                .unwrap_or(&[]);
            if let Some(dst) = output.as_mut().and_then(|view| view.channel_mut(channel)) {
                for (frame, sample) in dst.iter_mut().take(frames).enumerate() {
                    *sample = main.get(frame).copied().unwrap_or(0.0)
                        + key.get(frame).copied().unwrap_or(0.0) * 0.5;
                }
            }
        }
    }
}

fn golden(channel: usize, frame: usize, swapped: bool) -> f32 {
    if frame >= CLIP_FRAMES {
        return 0.0;
    }
    let key_channel = if swapped { 1 - channel } else { channel };
    let main = fixture_sample_f32(channel, frame);
    let key = fixture_sample_f32(key_channel, KEY_OFFSET + frame);
    // The authored strip fader follows the test processor. Its .5
    // leaves ample headroom in the real F32 WAV.
    (main + 0.5 * key) * 0.5
}

fn assert_wav(path: &Path, swapped: bool) {
    // Independent RIFF traversal, not the exporter or RT's own output.
    let bytes = fs::read(path).unwrap();
    assert_eq!(&bytes[..4], b"RIFF");
    assert_eq!(&bytes[8..12], b"WAVE");
    let mut rest = &bytes[12..];
    while rest.len() >= 8 {
        let length = u32::from_le_bytes(rest[4..8].try_into().unwrap()) as usize;
        if &rest[..4] == b"data" {
            assert_eq!(length, OUTPUT_FRAMES * 2 * 4);
            let (samples, tail) = rest[8..8 + length].as_chunks::<4>();
            assert_eq!(tail, b"");
            for (index, sample) in samples.iter().enumerate() {
                assert_eq!(
                    u32::from_le_bytes(*sample),
                    golden(index % 2, index / 2, swapped).to_bits(),
                    "WAV sample {index}, swapped={swapped}"
                );
            }
            return;
        }
        rest = &rest[8 + length + length % 2..];
    }
    panic!("exported WAV has no data chunk");
}

#[derive(Clone, Copy)]
struct KeyRoute {
    processor: ProcessorId,
    main_port: SemanticPortId,
    key_port: SemanticPortId,
    edge: RoutingConnectionId,
}

fn assert_key_source_map(map: &RoutingSourceMap, route: KeyRoute) {
    assert!(matches!(
        map.connections[&route.edge],
        MappingResolution::Resolved(_)
    ));
    let MappingResolution::Resolved(node) =
        &map.semantic_nodes[&SemanticNodeRef::Processor(route.processor)]
    else {
        panic!("missing processor in source map");
    };
    let MappingResolution::Resolved(main) = &map.ports[&route.main_port] else {
        panic!("missing main port in source map");
    };
    let MappingResolution::Resolved(key) = &map.ports[&route.key_port] else {
        panic!("missing key port in source map");
    };
    assert_eq!(main.node, *node);
    assert_eq!(key.node, *node);
    assert_ne!(main.port, key.port);
}

fn assert_runtime_and_offline(
    c: &ProjectController,
    root: &Path,
    label: &str,
    route: KeyRoute,
    swapped: bool,
) {
    let revision = c.live_revision();
    let project = c.live();
    let snapshot = RenderSnapshot::freeze(c, root.join("media"));
    let path = root.join(format!("{label}.wav"));
    let mut host = StaticProcessorHost::new();
    host.insert(route.processor, Box::new(KeyBlend));
    let receipt = completed(export_with_host(
        &snapshot,
        &export_request(path.clone(), 2),
        OutputHooks::default(),
        &ExportJob::new(),
        &mut host,
    ));
    assert_same_revision_evidence(&receipt.source_map, project, revision, BuildMode::Offline);
    assert_key_source_map(&receipt.source_map, route);
    assert_wav(&path, swapped);

    let mut engine = RoutingEngine::new(
        engine_config(2),
        RuntimeInstanceId(1),
        RuntimeClockEpochRef(1),
    );
    let mut host = StaticProcessorHost::new();
    host.insert(route.processor, Box::new(KeyBlend));
    engine.set_processor_host(Box::new(host));
    let deps = routing_deps(project, &root.join("media"), &|_| Some(canonical_format()));
    let prepared = engine
        .prepare(&realtime_request(revision), project, revision, deps)
        .unwrap()
        .expect_built();
    assert_same_revision_evidence(&prepared.source_map, project, revision, BuildMode::Realtime);
    assert_key_source_map(&prepared.source_map, route);
    engine.publish(prepared, project, revision).unwrap();
    let report = engine.run(2, PumpPolicy::Every(1)).unwrap();
    assert!(matches!(
        engine.receipt().unwrap().state,
        synvelis_project::RoutingActivationState::Active { .. }
    ));
    assert_eq!(report.frames, u64::try_from(OUTPUT_FRAMES).unwrap());
    assert_eq!(report.pcm.len(), 2);
    for (channel, plane) in report.pcm.iter().enumerate() {
        assert_eq!(plane.len(), OUTPUT_FRAMES);
        assert!(plane.iter().any(|sample| *sample != 0.0));
        for (frame, sample) in plane.iter().enumerate() {
            assert_eq!(
                sample.to_bits(),
                golden(channel, frame, swapped).to_bits(),
                "RT {label} ch{channel} frame{frame}"
            );
        }
    }
}

#[test]
#[allow(clippy::too_many_lines)] // one explicit key route and paired PCM/approval/Undo assertions
fn explicit_stereo_sidechain_map_reaches_only_the_selected_key_input() {
    let root = scratch("explicit-sidechain-map");
    let mut c = controller();
    let source = import_stereo(&mut c, &root, 4_800);
    let main_lane = lane(&mut c);
    let key_lane = lane(&mut c);
    add_clip(&mut c, main_lane, source, 0, 256);
    let key_clip = add_clip(&mut c, key_lane, source, 0, 256);
    apply(
        &mut c,
        ProjectOp::SetClipPlayback {
            clip_id: key_clip,
            playback: natural_playback(i64::try_from(KEY_OFFSET).unwrap(), 256),
        },
    );
    let strip_for = |lane_id| {
        c.live()
            .routing
            .strip_of_track(c.live().lanes[&lane_id].track_id)
            .unwrap()
            .id
    };
    let main = strip_for(main_lane);
    let key = strip_for(key_lane);
    let master = c.live().routing.buses[&c.live().routing.master].strip;
    let key_out = policy_port(c.live(), key, PortDirection::Output);
    let master_in = policy_port(c.live(), master, PortDirection::Input);
    let key_dry = c
        .live()
        .routing
        .connections
        .values()
        .find(|conn| conn.source == key_out && conn.destination == master_in)
        .unwrap()
        .id;
    // No key signal bypasses the processor as a second master feed.
    apply(
        &mut c,
        ProjectOp::RemoveConnection {
            connection_id: key_dry,
        },
    );
    let fader = c
        .live()
        .control
        .targets
        .values()
        .find(|target| {
            target.owner == ControlOwner::Strip(main) && target.role == ParameterRole::Fader
        })
        .unwrap()
        .id;
    apply(
        &mut c,
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.5,
        },
    );
    apply(
        &mut c,
        ProjectOp::InsertProcessor {
            strip_id: main,
            index: 0,
            name: "independent main/key fixture".into(),
            binding: ProcessorBinding::Resolved(PluginRef {
                descriptor: "test.key-blend".into(),
                version: "1.0".into(),
                capability_revision: 7,
            }),
            sidechain_input: true,
        },
    );
    let processor = *c.live().routing.processors.keys().next_back().unwrap();
    let input_port = |role| {
        c.live().routing.processors[&processor]
            .port_ids
            .iter()
            .copied()
            .find(|id| {
                let port = &c.live().routing.ports[id];
                port.direction == PortDirection::Input && port.role == role
            })
            .unwrap()
    };
    let main_port = input_port(PortRole::Main);
    let key_port = input_port(PortRole::Sidechain);
    let generation = port_capability_generation(c.live());
    apply(
        &mut c,
        ProjectOp::Routing {
            intent: RoutingEditIntent {
                operation_id: "explicit-sidechain-identity".into(),
                expected_port_capability_generation: generation,
                edits: vec![RoutingEdit::CreateConnection {
                    temp_id: TempConnectionId(1),
                    source: PortRef::StripMain {
                        strip: StripRef::Existing(key),
                        direction: PortDirection::Output,
                    },
                    destination: PortRef::Existing(key_port),
                    kind: ConnectionKind::Sidechain,
                    channel_map: None,
                }],
                approved_conversion: ExplicitConversionPolicy::None,
            },
        },
    );
    let edge = c
        .live()
        .routing
        .connections
        .values()
        .find(|conn| conn.source == key_out && conn.destination == key_port)
        .unwrap()
        .id;
    let route = KeyRoute {
        processor,
        main_port,
        key_port,
        edge,
    };
    assert!(!c.live().routing.connections.contains_key(&key_dry));
    assert!(
        (0..CLIP_FRAMES).any(|f| { golden(0, f, false).to_bits() != golden(0, f, true).to_bits() })
    );
    let before = c.live().clone();
    let revision = c.live_revision();
    let history = c.history_states().count();
    assert_runtime_and_offline(&c, &root, "identity-key", route, false);

    let map = ExplicitChannelMap {
        entries: vec![1, 0],
    };
    let mut intent = RoutingEditIntent {
        operation_id: "explicit-sidechain-map".into(),
        expected_port_capability_generation: port_capability_generation(&before),
        edits: vec![RoutingEdit::ChangeChannelMap {
            connection: ConnectionRef::Existing(edge),
            channel_map: Some(map.clone()),
        }],
        approved_conversion: ExplicitConversionPolicy::None,
    };
    let command = |intent| Command {
        expected_revision: revision,
        op: ProjectOp::Routing { intent },
    };
    let error = c.apply(command(intent.clone())).unwrap_err();
    assert!(
        error.to_string().contains("routing-requires-decision"),
        "{error}"
    );
    assert_eq!(c.live(), &before);
    assert_eq!(c.live_revision(), revision);
    assert_eq!(c.history_states().count(), history);
    assert_runtime_and_offline(&c, &root, "refused-key", route, false);

    intent.approved_conversion = ExplicitConversionPolicy::Approved;
    c.apply(command(intent)).unwrap();
    assert_eq!(c.live_revision().0, revision.0 + 1);
    assert_eq!(c.history_states().count(), history + 1);
    let mut expected = before.clone();
    expected
        .routing
        .connections
        .get_mut(&edge)
        .unwrap()
        .channel_map = Some(map);
    assert_eq!(c.live(), &expected);
    assert_eq!(
        port_capability_generation(c.live()),
        port_capability_generation(&before)
    );
    assert_runtime_and_offline(&c, &root, "swapped-key", route, true);

    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &before);
    assert_runtime_and_offline(&c, &root, "undone-key", route, false);
}

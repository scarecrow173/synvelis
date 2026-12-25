//! Real stereo index mapping on a persistently approved, gain-bearing Send.
//! Identity/dry PCM and the independent swapped wet contribution stay
//! distinguishable in both Realtime and Offline at ordinary 256-frame blocks.

use super::*;
use synvelis_player::fixture::fixture_sample_f32;
use synvelis_project::{
    BusKind, ConnectionKind, ControlOwner, ExplicitChannelMap, ExplicitConversionPolicy,
    InMemoryStore, MappingResolution, ParameterRole, PortRef, RoutingConnectionId, RoutingEdit,
    RoutingEditIntent, SendGainSpec, SendTap, StripRef, TempConnectionId, TempSendId,
};

const CLIP_FRAMES: usize = 256;
const OUTPUT_FRAMES: usize = 512;

fn golden(channel: usize, frame: usize, wet: bool) -> f32 {
    if frame >= CLIP_FRAMES {
        return 0.0;
    }
    let dry = fixture_sample_f32(channel, frame) * 0.25;
    if wet {
        dry + fixture_sample_f32(1 - channel, frame) * 0.5
    } else {
        dry
    }
}

fn assert_wav(path: &Path, wet: bool) {
    // Independently traverse the exported RIFF chunks; don't use the
    // exporter itself or RT output as the PCM decoding oracle.
    let bytes = fs::read(path).unwrap();
    assert_eq!(&bytes[..4], b"RIFF");
    assert_eq!(&bytes[8..12], b"WAVE");
    let mut rest = &bytes[12..];
    while rest.len() >= 8 {
        let length = u32::from_le_bytes(rest[4..8].try_into().unwrap()) as usize;
        if &rest[..4] == b"data" {
            assert_eq!(length, OUTPUT_FRAMES * 2 * 4);
            let (samples, tail) = rest[8..8 + length].as_chunks::<4>();
            assert!(tail.is_empty());
            for (index, sample) in samples.iter().enumerate() {
                assert_eq!(
                    u32::from_le_bytes(*sample),
                    golden(index % 2, index / 2, wet).to_bits(),
                    "WAV sample {index}, wet={wet}"
                );
            }
            return;
        }
        rest = &rest[8 + length + length % 2..];
    }
    panic!("exported WAV has no data chunk");
}

fn assert_runtime_and_offline(
    c: &ProjectController,
    root: &Path,
    label: &str,
    main: RoutingConnectionId,
    send: Option<RoutingConnectionId>,
) {
    let revision = c.live_revision();
    let project = c.live();
    let snapshot = RenderSnapshot::freeze(c, root.join("media"));
    let path = root.join(format!("{label}.wav"));
    let receipt = completed(export(
        &snapshot,
        &export_request(path.clone(), 2),
        OutputHooks::default(),
        &ExportJob::new(),
    ));
    assert_same_revision_evidence(&receipt.source_map, project, revision, BuildMode::Offline);
    assert_wav(&path, send.is_some());

    let mut engine = RoutingEngine::new(
        engine_config(2),
        RuntimeInstanceId(1),
        RuntimeClockEpochRef(1),
    );
    let deps = routing_deps(project, &root.join("media"), &|_| Some(canonical_format()));
    let prepared = engine
        .prepare(&realtime_request(revision), project, revision, deps)
        .unwrap()
        .expect_built();
    let player_map = prepared.source_map.clone();
    assert_same_revision_evidence(&player_map, project, revision, BuildMode::Realtime);
    for map in [&player_map, &receipt.source_map] {
        assert!(matches!(
            map.connections[&main],
            MappingResolution::Resolved(_)
        ));
        if let Some(edge) = send {
            assert!(matches!(
                map.connections[&edge],
                MappingResolution::Resolved(_)
            ));
        } else {
            assert!(project.routing.sends.is_empty());
        }
    }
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
        for (frame, sample) in plane.iter().enumerate() {
            assert_eq!(
                sample.to_bits(),
                golden(channel, frame, send.is_some()).to_bits(),
                "RT {label} ch{channel} frame{frame}"
            );
        }
    }
}

#[test]
#[allow(clippy::too_many_lines)] // one contiguous approval → RT/WAV → reload → Undo contract
fn explicit_stereo_send_index_map_preserves_approved_pcm_in_both_consumers() {
    let root = scratch("explicit-send-map");
    let mut c = controller();
    let source = import_stereo(&mut c, &root, 4_800);
    let lane = lane(&mut c);
    add_clip(&mut c, lane, source, 0, 256);
    let track = c.live().lanes[&lane].track_id;
    let strip = c.live().routing.strip_of_track(track).unwrap().id;
    let master = c.live().routing.buses[&c.live().routing.master].strip;
    let fader = c
        .live()
        .control
        .targets
        .values()
        .find(|target| {
            target.owner == ControlOwner::Strip(strip) && target.role == ParameterRole::Fader
        })
        .unwrap()
        .id;
    apply(
        &mut c,
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.25,
        },
    );

    apply(
        &mut c,
        ProjectOp::AddBus {
            name: "return".into(),
            kind: BusKind::Return,
        },
    );
    let ret = c
        .live()
        .routing
        .buses
        .values()
        .find(|bus| bus.kind == BusKind::Return)
        .unwrap()
        .strip;
    let src = policy_port(c.live(), strip, PortDirection::Output);
    let dst = policy_port(c.live(), ret, PortDirection::Input);
    let ret_out = policy_port(c.live(), ret, PortDirection::Output);
    let master_in = policy_port(c.live(), master, PortDirection::Input);
    apply(
        &mut c,
        ProjectOp::AddConnection {
            source: ret_out,
            destination: master_in,
            kind: ConnectionKind::Main,
            channel_map: None,
        },
    );
    let main = c
        .live()
        .routing
        .connections
        .values()
        .find(|conn| conn.source == src && conn.destination == master_in)
        .unwrap()
        .id;
    // The non-symmetric actual file makes identity wet different from
    // swapped wet, while the different dry/Pre-fader gains distinguish
    // the selected Send tap from an accidental post-fader feed.
    assert!(
        (0..CLIP_FRAMES)
            .any(|f| { fixture_sample_f32(0, f).to_bits() != fixture_sample_f32(1, f).to_bits() })
    );
    let before = c.live().clone();
    let revision = c.live_revision();
    let history = c.history_states().count();
    assert_runtime_and_offline(&c, &root, "dry", main, None);

    let map = ExplicitChannelMap {
        entries: vec![1, 0],
    };
    let mut intent = RoutingEditIntent {
        operation_id: "explicit-send-map-approval".into(),
        expected_port_capability_generation: port_capability_generation(&before),
        edits: vec![RoutingEdit::CreateSend {
            temp_id: TempSendId(1),
            temp_connection: TempConnectionId(1),
            source: PortRef::StripMain {
                strip: StripRef::Existing(strip),
                direction: PortDirection::Output,
            },
            destination: PortRef::StripMain {
                strip: StripRef::Existing(ret),
                direction: PortDirection::Input,
            },
            tap: SendTap::PreFader,
            level: SendGainSpec::Create {
                name: "send-level".into(),
                initial: 0.5,
            },
            channel_map: Some(map.clone()),
        }],
        approved_conversion: ExplicitConversionPolicy::None,
    };
    let command = |intent| Command {
        expected_revision: revision,
        op: ProjectOp::Routing { intent },
    };
    let err = c.apply(command(intent.clone())).unwrap_err();
    assert!(
        err.to_string().contains("routing-requires-decision"),
        "{err}"
    );
    assert_eq!(c.live(), &before);
    assert_eq!(c.live_revision(), revision);
    assert_eq!(c.history_states().count(), history);
    assert_runtime_and_offline(&c, &root, "refused", main, None);

    intent.approved_conversion = ExplicitConversionPolicy::Approved;
    c.apply(command(intent)).unwrap();
    assert_eq!(c.live_revision().0, revision.0 + 1);
    assert_eq!(c.history_states().count(), history + 1);
    assert_eq!(c.live().routing.sends.len(), 1);
    assert_eq!(
        c.live().routing.connections.len(),
        before.routing.connections.len() + 1
    );
    assert_eq!(
        c.live().control.targets.len(),
        before.control.targets.len() + 1
    );
    assert_eq!(
        c.live().routing.connections[&main],
        before.routing.connections[&main]
    );
    let send = c.live().routing.sends.values().next().unwrap();
    let edge = send.connection;
    let conn = &c.live().routing.connections[&edge];
    assert_eq!(conn.kind, ConnectionKind::Send(send.id));
    assert_eq!(conn.source, src);
    assert_eq!(conn.destination, dst);
    assert_eq!(conn.channel_map, Some(map));
    let target = &c.live().control.targets[&send.gain_target.unwrap()];
    assert_eq!(target.owner, ControlOwner::Send(send.id));
    assert_eq!(target.role, ParameterRole::SendLevel);
    let mapped = c.live().clone();
    assert_runtime_and_offline(&c, &root, "approved", main, Some(edge));

    let mut store = InMemoryStore::new();
    c.save(&mut store).unwrap();
    let mut reopened = controller();
    reopened.load(&store).unwrap();
    assert_eq!(reopened.live(), &mapped);
    assert_runtime_and_offline(&reopened, &root, "reopened", main, Some(edge));

    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &before);
    assert_runtime_and_offline(&c, &root, "undone", main, None);
}

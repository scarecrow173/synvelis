//! #1648: actual routing graph and offline export source isolation. The
//! fixtures use independent source windows, not gain-based assertions.
use super::*;
use synvelis_player::{
    fixture::fixture_sample_f32, lowering::NodeContent, routing_lower::SemanticInput,
};
use synvelis_project::{
    ConnectionKind, MappingResolution, RoutingConnectionId, SendId, SendMuteFollow, SendTap,
    StripId,
};

const FRAMES: usize = 512;
const OFFSETS: [usize; 4] = [0, 512, 1024, 1536];

struct Relay {
    c: ProjectController,
    root: PathBuf,
    // explicit Solo, Safe supplier, first relay, second relay.
    strips: [StripId; 4],
    clips: [ClipId; 4],
    b_main: RoutingConnectionId,
    main_relay: RoutingConnectionId,
    send: SendId,
    send_edge: RoutingConnectionId,
}

fn main_edge(project: &Project, strip: StripId) -> RoutingConnectionId {
    let source = policy_port(project, strip, PortDirection::Output);
    let master = project.routing.buses[&project.routing.master].strip;
    let destination = policy_port(project, master, PortDirection::Input);
    project
        .routing
        .connections
        .values()
        .find(|edge| {
            edge.source == source
                && edge.destination == destination
                && edge.kind == ConnectionKind::Main
        })
        .unwrap()
        .id
}

fn set_edge(c: &mut ProjectController, connection_id: RoutingConnectionId, enabled: bool) {
    apply(
        c,
        ProjectOp::SetConnectionEnabled {
            connection_id,
            enabled,
        },
    );
}

fn set_solo(c: &mut ProjectController, strip_id: StripId, soloed: bool) {
    apply(c, ProjectOp::SetStripSolo { strip_id, soloed });
}

fn set_safe(c: &mut ProjectController, strip_id: StripId, solo_safe: bool) {
    apply(
        c,
        ProjectOp::SetStripSoloSafe {
            strip_id,
            solo_safe,
        },
    );
}

fn fixture(name: &str) -> Relay {
    let root = scratch(name);
    let mut c = controller();
    let source = import_stereo(&mut c, &root, FRAMES * OFFSETS.len());
    let mut strips = Vec::new();
    let mut clips = Vec::new();
    for offset in OFFSETS {
        let lane_id = lane(&mut c);
        let track_id = c.live().lanes[&lane_id].track_id;
        strips.push(c.live().routing.strip_of_track(track_id).unwrap().id);
        apply(
            &mut c,
            ProjectOp::AddClip {
                lane_id,
                source_id: source,
                placement: media_placement(0, u64::try_from(FRAMES).unwrap(), 48_000),
                playback: natural_playback(
                    i64::try_from(offset).unwrap(),
                    i64::try_from(FRAMES).unwrap(),
                ),
            },
        );
        clips.push(*c.live().clips.keys().next_back().unwrap());
    }
    let strips: [StripId; 4] = strips.try_into().unwrap();
    let [_, safe, b, d] = strips;
    let c_main = main_edge(c.live(), safe);
    let b_main = main_edge(c.live(), b);
    set_edge(&mut c, c_main, false);
    set_edge(&mut c, b_main, false);
    let c_out = policy_port(c.live(), safe, PortDirection::Output);
    let b_in = policy_port(c.live(), b, PortDirection::Input);
    apply(
        &mut c,
        ProjectOp::AddConnection {
            source: c_out,
            destination: b_in,
            kind: ConnectionKind::Main,
            channel_map: None,
        },
    );
    let main_relay = *c.live().routing.connections.keys().next_back().unwrap();
    let b_out = policy_port(c.live(), b, PortDirection::Output);
    let d_in = policy_port(c.live(), d, PortDirection::Input);
    apply(
        &mut c,
        ProjectOp::AddSend {
            source: b_out,
            destination: d_in,
            tap: SendTap::PreFader,
            gain_target: None,
        },
    );
    let send = *c.live().routing.sends.keys().next_back().unwrap();
    let send_edge = c.live().routing.sends[&send].connection;
    set_safe(&mut c, safe, true);
    Relay {
        c,
        root,
        strips,
        clips: clips.try_into().unwrap(),
        b_main,
        main_relay,
        send,
        send_edge,
    }
}

fn expected(channel: usize, frame: usize, mask: [bool; 4]) -> f32 {
    // All fixture values are dyadic PCM16; addition is bit exact within
    // this test's range. Different windows detect a leaked source.
    OFFSETS
        .into_iter()
        .zip(mask)
        .filter(|(_, pass)| *pass)
        .map(|(offset, _)| fixture_sample_f32(channel, frame + offset))
        .sum()
}

fn assert_wav(path: &Path, mask: [bool; 4]) {
    let bytes = fs::read(path).unwrap();
    assert_eq!(&bytes[..4], b"RIFF");
    assert_eq!(&bytes[8..12], b"WAVE");
    let mut rest = &bytes[12..];
    while rest.len() >= 8 {
        let length = u32::from_le_bytes(rest[4..8].try_into().unwrap()) as usize;
        if &rest[..4] == b"data" {
            assert_eq!(length, FRAMES * 2 * 4);
            let (samples, tail) = rest[8..8 + length].as_chunks::<4>();
            assert!(tail.is_empty());
            for (index, sample) in samples.iter().enumerate() {
                assert_eq!(
                    u32::from_le_bytes(*sample),
                    expected(index % 2, index / 2, mask).to_bits(),
                    "offline frame{} ch{}",
                    index / 2,
                    index % 2
                );
            }
            return;
        }
        rest = &rest[8 + length + length % 2..];
    }
    panic!("rendered WAV has no data chunk");
}

fn assert_map(map: &RoutingSourceMap, clips: &[ClipId; 4], isolated: [bool; 4]) {
    for (&clip, gate) in clips.iter().zip(isolated) {
        assert_eq!(
            map.playback_bindings
                .iter()
                .any(|entry| entry.content == PlaybackContentRef::Clip(clip)),
            !gate,
            "actual feed mapping for {clip}"
        );
    }
}

fn assert_mix(f: &Relay, name: &str, mask: [bool; 4], isolated: [bool; 4], relays_pass: bool) {
    let project = f.c.live();
    let rev = f.c.live_revision();
    let media = f.root.join("media");
    let wav = f.root.join(format!("{name}.wav"));
    let receipt = completed(export(
        &RenderSnapshot::freeze(&f.c, media.clone()),
        &export_request(wav.clone(), 2),
        OutputHooks::default(),
        &ExportJob::new(),
    ));
    assert_wav(&wav, mask);
    assert_same_revision_evidence(&receipt.source_map, project, rev, BuildMode::Offline);
    assert_map(&receipt.source_map, &f.clips, isolated);
    let mut engine = RoutingEngine::new(
        engine_config(2),
        RuntimeInstanceId(1),
        RuntimeClockEpochRef(1),
    );
    let candidate = engine
        .prepare(
            &realtime_request(rev),
            project,
            rev,
            routing_deps(project, &media, &|_| Some(canonical_format())),
        )
        .unwrap()
        .expect_built();
    assert_eq!(candidate.playbacks.len(), f.clips.len());
    assert_same_revision_evidence(&candidate.source_map, project, rev, BuildMode::Realtime);
    assert_map(&candidate.source_map, &f.clips, isolated);
    for (binding, (&clip, gate)) in candidate.playbacks.iter().zip(f.clips.iter().zip(isolated)) {
        assert_eq!(binding.content, NodeContent::Clip(clip));
        assert_eq!(
            candidate
                .spec
                .connections()
                .iter()
                .any(|edge| edge.from().node == binding.node_id),
            !gate
        );
    }
    if relays_pass {
        for map in [&candidate.source_map, &receipt.source_map] {
            for edge in [f.main_relay, f.send_edge] {
                assert!(matches!(
                    map.connections[&edge],
                    MappingResolution::Resolved(_)
                ));
            }
        }
    }
    engine.publish(candidate, project, rev).unwrap();
    let report = engine.run(2, PumpPolicy::Every(1)).unwrap();
    assert!(matches!(
        engine.receipt().unwrap().state,
        synvelis_project::RoutingActivationState::Active { .. }
    ));
    assert_eq!(report.frames, u64::try_from(FRAMES).unwrap());
    assert_eq!(report.pcm.len(), 2);
    for (channel, plane) in report.pcm.iter().enumerate() {
        assert_eq!(plane.len(), FRAMES);
        for (frame, value) in plane.iter().enumerate() {
            assert_eq!(
                value.to_bits(),
                expected(channel, frame, mask).to_bits(),
                "{name}: rt {channel}/{frame}"
            );
        }
    }
}

#[test]
fn pure_safe_relay_rt_and_offline_keep_only_qualified_local_pcm_and_relay_edges() {
    let mut f = fixture("safe-relay");
    let [a, _, b, _] = f.strips;
    let none = [false; 4];
    let only_a_c = [true, true, false, false];
    let gates = [false, false, true, true];
    assert_mix(&f, "no-solo", [true; 4], none, true);
    set_solo(&mut f.c, a, true);
    let isolated_project = f.c.live().clone();
    assert_mix(&f, "isolated-b-and-d", only_a_c, gates, true);
    set_safe(&mut f.c, b, true);
    assert_mix(
        &f,
        "b-safe",
        [true, true, true, false],
        [false, false, false, true],
        true,
    );
    assert!(f.c.undo().unwrap());
    assert_eq!(f.c.live(), &isolated_project);
    assert_mix(&f, "undo-b-safe", only_a_c, gates, true);
    assert!(f.c.redo().unwrap());
    assert_mix(
        &f,
        "redo-b-safe",
        [true, true, true, false],
        [false, false, false, true],
        true,
    );
    assert!(f.c.undo().unwrap());

    apply(
        &mut f.c,
        ProjectOp::SetStripMute {
            strip_id: b,
            muted: true,
        },
    );
    assert_mix(&f, "b-muted", [true, false, false, false], none, false);
    apply(
        &mut f.c,
        ProjectOp::SetSendMuteFollow {
            send_id: f.send,
            mute_follow: SendMuteFollow::IgnoreSourceMute,
        },
    );
    assert_mix(&f, "b-explicit-pre", only_a_c, gates, true);
    set_edge(&mut f.c, f.send_edge, false);
    assert_mix(
        &f,
        "b-exception-disabled",
        [true, false, false, false],
        none,
        false,
    );
    assert!(f.c.undo().unwrap()); // restore send
    assert!(f.c.undo().unwrap()); // restore Follow
    assert!(f.c.undo().unwrap()); // unmute B
    assert_eq!(f.c.live(), &isolated_project);

    // Single-relay Main path: selecting B is valid and restores B's
    // local clip, but D has no authority to play.
    set_edge(&mut f.c, f.send_edge, false);
    set_edge(&mut f.c, f.b_main, true);
    assert_mix(
        &f,
        "main-relay",
        only_a_c,
        [false, false, true, false],
        false,
    );
    set_solo(&mut f.c, b, true);
    assert_mix(&f, "explicit-b", [true, true, true, false], none, false);
}

fn assert_live(f: &Relay, b_enabled: bool) {
    let rev = f.c.live_revision();
    let project = f.c.live();
    let muted = if b_enabled {
        [false, false, false, true]
    } else {
        [false, false, true, true]
    };
    let (mut control, mut rt) = RoutingEngine::new(
        engine_config(2),
        RuntimeInstanceId(1),
        RuntimeClockEpochRef(1),
    )
    .split_rt_ownership();
    let media = f.root.join("media");
    let mut deps = routing_deps(project, &media, &|_| Some(canonical_format()));
    let inputs = &f.strips[1..];
    deps.inputs = inputs
        .iter()
        .map(|&strip| SemanticInput { strip })
        .collect();
    let candidate = control
        .prepare(&realtime_request(rev), project, rev, deps)
        .unwrap()
        .expect_built();
    assert_map(&candidate.source_map, &f.clips, muted);
    let bindings = candidate.inputs.clone();
    assert_eq!(bindings.len(), 3);
    for (i, binding) in bindings.iter().enumerate() {
        assert_eq!(binding.strip, inputs[i]);
        assert_eq!(
            candidate
                .spec
                .connections()
                .iter()
                .any(|edge| edge.from().node == binding.node_id),
            !muted[i + 1]
        );
    }
    let sink = candidate.device_in;
    control.publish(candidate, project, rev).unwrap();
    for _ in 0..4 {
        control.pump_prefetch();
    }
    rt.process(256).unwrap(); // install published graph before writing boundaries
    let _ = control.poll_activation();
    assert!(matches!(
        control.receipt().unwrap().state,
        synvelis_project::RoutingActivationState::Active { .. }
    ));
    for (binding, value) in bindings.iter().zip([0.125, 0.25, 0.5]) {
        let mut writer = rt
            .input_writer(binding.out_port, 256)
            .expect("declared live boundary exists even when isolated");
        for channel in 0..2 {
            writer.data.channel_mut(channel).unwrap()[..256].fill(value);
        }
    }
    rt.process(256).unwrap();
    let out = rt.output_reader(sink).unwrap();
    let mask = [true, true, b_enabled, false];
    let live = if b_enabled { 0.375 } else { 0.125 };
    for channel in 0..2 {
        for (index, value) in out.data.channel(channel).unwrap()[..256].iter().enumerate() {
            assert_eq!(
                value.to_bits(),
                (expected(channel, 256 + index, mask) + live).to_bits(),
                "actual live relay ch{channel} frame{index}"
            );
        }
    }
}

#[test]
fn pure_safe_relay_uses_actual_input_boundary_without_leaking_unselected_live_audio() {
    let mut f = fixture("safe-live-relay");
    let [a, _, b, _] = f.strips;
    set_solo(&mut f.c, a, true);
    assert_live(&f, false);
    set_safe(&mut f.c, b, true);
    assert_live(&f, true);
}

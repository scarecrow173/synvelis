//! #1656: isolate every active Comp segment and overlap without
//! changing the authored comp, effective projection, prepared ordering,
//! or non-RT/RT source ownership.
use super::*;
use synvelis_player::lowering::OverlapSide;
use synvelis_project::{
    ConnectionKind, MappingResolution, PlaybackContentRef, PlaybackOverlapSide, PortDirection,
    RoutingConnectionId, RoutingSourceMap, SemanticPortId, StripId,
};

const FRAMES: u64 = 104_000;
const LOCAL_FRAMES: usize = 512;
const A_OFFSET: usize = 260_000;
const C_OFFSET: usize = 300_000;

fn add_track_clip(c: &mut ProjectController, source_id: SourceId, offset: usize) -> StripId {
    pop(
        c,
        ProjectOp::AddTrack {
            name: "independent".into(),
        },
    );
    let track_id = *c.live().tracks.keys().next_back().unwrap();
    pop(c, ProjectOp::AddTrackStrip { track_id });
    pop(c, ProjectOp::AddLane { track_id });
    let lane_id = *c.live().tracks[&track_id].lane_ids.last().unwrap();
    pop(
        c,
        ProjectOp::AddClip {
            lane_id,
            source_id,
            placement: media_placement(0, i64::try_from(LOCAL_FRAMES).unwrap()),
            playback: natural_playback(
                i64::try_from(offset).unwrap(),
                i64::try_from(LOCAL_FRAMES).unwrap(),
            ),
        },
    );
    c.live().routing.strip_of_track(track_id).unwrap().id
}

fn port(p: &Project, strip: StripId, direction: PortDirection) -> SemanticPortId {
    p.routing.strips[&strip]
        .port_ids
        .iter()
        .copied()
        .find(|id| p.routing.ports[id].direction == direction)
        .unwrap()
}

fn route_safe_through_comp(
    c: &mut ProjectController,
    source: SourceId,
    relay: StripId,
) -> RoutingConnectionId {
    let a = add_track_clip(c, source, A_OFFSET);
    let safe = add_track_clip(c, source, C_OFFSET);
    let out = port(c.live(), safe, PortDirection::Output);
    let master = c.live().routing.buses[&c.live().routing.master].strip;
    let master_in = port(c.live(), master, PortDirection::Input);
    let direct = c
        .live()
        .routing
        .connections
        .values()
        .find(|edge| {
            edge.source == out && edge.destination == master_in && edge.kind == ConnectionKind::Main
        })
        .unwrap()
        .id;
    pop(
        c,
        ProjectOp::SetConnectionEnabled {
            connection_id: direct,
            enabled: false,
        },
    );
    let input = port(c.live(), relay, PortDirection::Input);
    pop(
        c,
        ProjectOp::AddConnection {
            source: out,
            destination: input,
            kind: ConnectionKind::Main,
            channel_map: None,
        },
    );
    let edge = *c.live().routing.connections.keys().next_back().unwrap();
    pop(
        c,
        ProjectOp::SetStripSolo {
            strip_id: a,
            soloed: true,
        },
    );
    pop(
        c,
        ProjectOp::SetStripSoloSafe {
            strip_id: safe,
            solo_safe: true,
        },
    );
    edge
}

fn content_ref(content: NodeContent) -> PlaybackContentRef {
    match content {
        NodeContent::FrozenTrack(track) => PlaybackContentRef::FrozenTrack(track),
        NodeContent::Clip(clip) => PlaybackContentRef::Clip(clip),
        NodeContent::CompSegment { comp_id, region_id } => {
            PlaybackContentRef::CompSegment { comp_id, region_id }
        }
        NodeContent::CompOverlap {
            comp_id,
            transition_id,
            side,
        } => PlaybackContentRef::CompOverlap {
            comp_id,
            transition_id,
            side: match side {
                OverlapSide::Left => PlaybackOverlapSide::Left,
                OverlapSide::Right => PlaybackOverlapSide::Right,
            },
        },
    }
}

fn assert_binding_map(
    map: &RoutingSourceMap,
    plans: &[PlaybackPlan],
    isolated: bool,
    edge: RoutingConnectionId,
) {
    let expected: Vec<_> = plans
        .iter()
        .filter(|p| !isolated || p.content.comp_id().is_none())
        .map(|p| content_ref(p.content))
        .collect();
    let actual: Vec<_> = map.playback_bindings.iter().map(|b| b.content).collect();
    assert_eq!(actual, expected, "actual provenance is only for feed edges");
    assert!(matches!(
        map.connections[&edge],
        MappingResolution::Resolved(_)
    ));
}

fn assert_plan_authority(plans: &[PlaybackPlan], baseline: &[PlaybackPlan]) {
    assert_eq!(plans.len(), baseline.len() + 2);
    let comps: Vec<_> = plans
        .iter()
        .filter(|p| p.content.comp_id().is_some())
        .collect();
    assert_eq!(comps.len(), 10);
    for (actual, expected) in comps.into_iter().zip(baseline) {
        assert_eq!(actual.content, expected.content);
        assert_eq!(actual.source_id, expected.source_id);
        assert_eq!(actual.window, expected.window);
        assert_eq!(actual.fade, expected.fade);
        assert_eq!(actual.canonical, expected.canonical);
    }
}

fn assert_rendered_comp(
    c: &ProjectController,
    root: &Path,
    edge: RoutingConnectionId,
    baseline: &[PlaybackPlan],
    baseline_skips: &[SkippedPlayback],
    comp: Option<&[Vec<f32>]>,
    label: &str,
) {
    let isolated = comp.is_none();
    let project = c.live();
    let revision = c.live_revision();
    let media = root.join("media");
    let (plans, skips) = plan_playbacks(project, &|_| Some(canonical()), &engine());
    assert_eq!(
        skips.as_slice(),
        baseline_skips,
        "supersession and explicit silence unchanged"
    );
    assert_plan_authority(&plans, baseline);
    let clips: Vec<PreparedClip> = plans
        .iter()
        .map(|p| prepare(project, p.source_id, &media, &prefetch()).unwrap())
        .collect();
    let mut rt = RoutingEngine::new(engine(), RuntimeInstanceId(1), RuntimeClockEpochRef(1));
    let candidate = rt
        .prepare(
            &request(1, revision),
            project,
            revision,
            RoutingDeps {
                canonical_of: &|_| Some(canonical()),
                clips,
                inputs: Vec::new(),
                engine_config_generation: 1,
                source_format_generation: 1,
            },
        )
        .unwrap()
        .expect_built();
    assert_eq!(candidate.playbacks.len(), plans.len());
    for (binding, plan) in candidate.playbacks.iter().zip(&plans) {
        assert_eq!(binding.content, plan.content);
        assert_eq!(binding.source_id, plan.source_id);
        assert_eq!(binding.window, plan.window);
        assert_eq!(binding.fade, plan.fade);
        assert_eq!(
            candidate
                .spec
                .connections()
                .iter()
                .any(|e| e.from().node == binding.node_id),
            !isolated || plan.content.comp_id().is_none()
        );
    }
    assert_binding_map(&candidate.source_map, &plans, isolated, edge);
    rt.publish(candidate, project, revision).unwrap();
    let report = rt.run(blocks_for(FRAMES), PumpPolicy::Every(1)).unwrap();
    assert!(matches!(
        rt.receipt().unwrap().state,
        synvelis_project::RoutingActivationState::Active { .. }
    ));
    let actual_rt = trim(&report, FRAMES);
    let (actual_offline, map) =
        run_export_evidence(c, &media, &root.join(format!("{label}.wav")), FRAMES);
    assert_binding_map(&map, &plans, isolated, edge);
    let want: Vec<Vec<f32>> = (0..usize::from(CHANNELS))
        .map(|channel| {
            (0..usize::try_from(FRAMES).unwrap())
                .map(|frame| {
                    // A/C only overlap the first un-faded Comp region: every input
                    // there is PCM16 dyadic, and later Comp fades equal the actual
                    // separately rendered reference without additional sums.
                    let comp_sample = comp.map_or(0.0, |pcm| pcm[channel][frame]);
                    if frame < LOCAL_FRAMES {
                        fixture_sample_f32(channel, frame + A_OFFSET)
                            + (fixture_sample_f32(channel, frame + C_OFFSET) + comp_sample)
                    } else {
                        comp_sample
                    }
                })
                .collect()
        })
        .collect();
    assert_planes(&actual_rt, &want, label);
    assert_planes(&actual_offline, &want, label);
}

#[test]
fn pure_safe_relay_isolates_actual_adopted_comp_segments_and_overlaps_until_explicit_safe() {
    let root = scratch("safe-comp");
    let media = root.join("media");
    let (mut c, fx) = comp_project_s1(&root);
    let relay = c
        .live()
        .routing
        .strip_of_track(c.live().lanes[&fx.lane].track_id)
        .unwrap()
        .id;
    let (baseline, skips) = plan_playbacks(c.live(), &|_| Some(canonical()), &engine());
    assert_eq!(baseline.len(), 10);
    assert_tempo_windows(&baseline, &fx);
    let reference = trim(&run_engine(&c, &media, FRAMES).unwrap(), FRAMES);
    let reference_offline = run_export(&c, &media, &root.join("reference.wav"), FRAMES);
    assert_planes(&reference, &reference_offline, "original Comp");
    for (channel, plane) in reference.iter().enumerate() {
        assert_eq!(plane[0], expected_at(&baseline, channel, 0));
        assert_eq!(plane[80_000], expected_at(&baseline, channel, 80_000));
    }
    let edge = route_safe_through_comp(&mut c, fx.source, relay);
    let isolated = c.live().clone();
    let raw = fingerprint(&c, &media, fx.source);
    assert_rendered_comp(&c, &root, edge, &baseline, &skips, None, "isolated");
    raw.assert_unchanged(&c, &media, fx.source);

    pop(
        &mut c,
        ProjectOp::SetStripSoloSafe {
            strip_id: relay,
            solo_safe: true,
        },
    );
    let raw = fingerprint(&c, &media, fx.source);
    assert_rendered_comp(
        &c,
        &root,
        edge,
        &baseline,
        &skips,
        Some(&reference),
        "explicit-safe",
    );
    raw.assert_unchanged(&c, &media, fx.source);
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &isolated);
    let raw = fingerprint(&c, &media, fx.source);
    assert_rendered_comp(&c, &root, edge, &baseline, &skips, None, "undo-safe");
    raw.assert_unchanged(&c, &media, fx.source);
}

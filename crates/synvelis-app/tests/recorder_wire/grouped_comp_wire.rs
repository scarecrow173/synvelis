//! Actual callback -> published canonical WAV -> grouped Comp product
//! operation -> Player. No real-device synchronization claim.
use super::*;
use synvelis_app::{SessionEngineConfig, SessionRoutingEngine};
use synvelis_player::{EngineConfig, PumpPolicy};
use synvelis_project::{
    ActivateGroupedComp, BuildBudget, BuildMode, CompCandidateRef, CompId, CompOp, CompRegionId,
    FadeShape, GroupedCompMember, LaneId, MusicalRange, MusicalTick, PlaybackMapping, ProjectRange,
    RecordingSessionId, TakeGroupId,
};
use synvelis_workspace::EnginePort;

const ACTIVATE: &str = "syn.comp.group.activate";

fn project_range(start: i64, end: i64) -> ProjectRange {
    ProjectRange::Musical(
        MusicalRange::try_new(MusicalTick::new(start), MusicalTick::new(end)).unwrap(),
    )
}

fn revision(f: &Fixture) -> u64 {
    f.svc.borrow().app().workspace().session().revision().0
}

fn seed_tracks(f: &Fixture) -> [LaneId; 2] {
    let lanes = std::array::from_fn(|i| {
        apply_project(
            f,
            ProjectOp::AddTrack {
                name: format!("group {i}"),
            },
        );
        let track = with_live(f, |p| *p.tracks.keys().next_back().unwrap());
        apply_project(f, ProjectOp::AddLane { track_id: track });
        if with_live(f, |p| p.routing.strip_of_track(track).is_none()) {
            apply_project(f, ProjectOp::AddTrackStrip { track_id: track });
        }
        with_live(f, |p| *p.tracks[&track].lane_ids.last().unwrap())
    });
    apply_project(
        f,
        ProjectOp::RegisterClockEpoch {
            description: "same actual input callback".into(),
        },
    );
    lanes
}

fn capture(
    f: &mut Fixture,
    lanes: [LaneId; 2],
    staging: &std::path::Path,
    seed: u32,
) -> [TakeId; 2] {
    let device = inject_device(f, 4);
    let mut params = start_params(lanes[0], staging);
    params["targets"] = json!([
        {"lane": lanes[0].to_tagged(), "channels": 2},
        {"lane": lanes[1].to_tagged(), "channels": 2}
    ]);
    params["streams"] = json!([{
        "channels": 4,
        "taps": [
            {"stream_index": 0, "channel_map": [0,1]},
            {"stream_index": 1, "channel_map": [2,3]}
        ]
    }]);
    let started = ok(&mut f.rt, "syn.recorder.start", params);
    let session = RecordingSessionId::from_tagged(started["session_id"].as_str().unwrap()).unwrap();
    let stream = device.stream(0);
    let mut stream = stream.lock().unwrap();
    stream.pcm = MockPcm { seed };
    stream.deliver(500);
    drop(stream);
    ok(&mut f.rt, "syn.recorder.pump", json!({}));
    ok(&mut f.rt, "syn.recorder.stop", json!({}));
    ok(&mut f.rt, "syn.recorder.commit", json!({}));
    with_live(f, |p| {
        let takes: [TakeId; 2] = std::array::from_fn(|i| {
            p.recording
                .takes
                .values()
                .find(|t| t.session_id == session && t.lane_id == lanes[i])
                .unwrap()
                .id
        });
        assert_eq!(
            p.recording.takes[&takes[0]].pass_id,
            p.recording.takes[&takes[1]].pass_id
        );
        assert_eq!(p.recording.applied_commits[&session].take_ids.len(), 2);
        takes
    })
}

fn group(f: &Fixture, lane: LaneId, first: TakeId, second: TakeId) -> TakeGroupId {
    apply_synvelis(
        f,
        SynvelisOp::Comp(CompOp::RegisterTakeGroup {
            lane_id: lane,
            target_range: project_range(0, 20),
            take_ids: vec![first, second],
            source_rate: RATE,
        }),
    );
    with_live(f, |p| *p.comp.take_groups.keys().next_back().unwrap())
}

fn create_comp(f: &Fixture, group: TakeGroupId) -> CompId {
    apply_synvelis(
        f,
        SynvelisOp::Comp(CompOp::CreateComp {
            take_group_id: group,
        }),
    );
    with_live(f, |p| *p.comp.comps.keys().next_back().unwrap())
}

fn region(
    f: &Fixture,
    comp: CompId,
    take: TakeId,
    range: ProjectRange,
    frame: i64,
) -> CompRegionId {
    apply_synvelis(
        f,
        SynvelisOp::Comp(CompOp::AddCompRegion {
            comp_id: comp,
            project_range: range,
            candidate: CompCandidateRef::Take {
                take_id: take,
                source_offset: SourceFrame::new(frame).unwrap(),
            },
            mapping: PlaybackMapping::Natural,
        }),
    );
    with_live(f, |p| *p.comp.regions.keys().next_back().unwrap())
}

fn full_comp(f: &Fixture, group: TakeGroupId, take: TakeId) -> GroupedCompMember {
    let comp = create_comp(f, group);
    region(f, comp, take, project_range(0, 20), 0);
    GroupedCompMember {
        take_group_id: group,
        comp_id: comp,
    }
}

fn selected(f: &Fixture, members: [GroupedCompMember; 2]) -> bool {
    with_live(f, |p| {
        members
            .iter()
            .all(|m| p.comp.take_groups[&m.take_group_id].active_comp_id == Some(m.comp_id))
    })
}

fn single(f: &Fixture, member: GroupedCompMember) {
    apply_synvelis(
        f,
        SynvelisOp::Comp(CompOp::SetActiveComp {
            take_group_id: member.take_group_id,
            comp_id: Some(member.comp_id),
        }),
    );
}

fn request(f: &Fixture, members: [GroupedCompMember; 2]) -> Value {
    json!({"expected_revision": revision(f), "selection": ActivateGroupedComp { members: members.to_vec() }})
}

fn assert_rejected(f: &mut Fixture, params: Value, code: &str) {
    let before = with_live(f, Clone::clone);
    let rev = revision(f);
    assert_eq!(err(&mut f.rt, ACTIVATE, params).code, code);
    assert_eq!(revision(f), rev);
    assert_eq!(with_live(f, Clone::clone), before);
}

fn actual_pcm(f: &Fixture, media: &std::path::Path) -> Vec<Vec<f32>> {
    let mut engine = SessionRoutingEngine::new(SessionEngineConfig {
        media_root: media.to_owned(),
        engine: EngineConfig {
            sample_rate: RATE,
            channels: 2,
            block_frames: 64,
        },
        prefetch: ruviform_media_reader::PrefetchConfig {
            channels: 2,
            sample_rate: RATE,
            block_frames: 64,
            block_count: 16,
        },
        budget: BuildBudget {
            max_nodes: 4096,
            max_connections: 16384,
            max_frames: 64,
        },
        mode: BuildMode::Realtime,
        runtime_instance: synvelis_project::RuntimeInstanceId(1),
        device_clock_epoch: synvelis_project::RuntimeClockEpochRef(1),
        engine_config_generation: 1,
    });
    {
        let service = f.svc.borrow();
        let session = service.app().workspace().session();
        engine.on_project_revision_for_owner(
            session.project(),
            session.revision(),
            &session.controller().baseline_identity(),
        );
    }
    engine.run(8, PumpPolicy::Every(1)).unwrap().pcm
}

fn assert_pcm(f: &Fixture, media: &std::path::Path, seed: u32) {
    let pcm = actual_pcm(f, media);
    assert_eq!(pcm.len(), 2);
    for (ch, plane) in pcm.iter().enumerate() {
        assert_eq!(plane.len(), 512);
        for (frame, sample) in plane.iter().enumerate() {
            let wanted = if frame < 500 {
                let pcm = MockPcm { seed };
                let frame = u64::try_from(frame).unwrap();
                let ch = u32::try_from(ch).unwrap();
                pcm.sample(frame, ch) + pcm.sample(frame, ch + 2)
            } else {
                0.0
            };
            assert_eq!(
                sample.to_bits(),
                wanted.to_bits(),
                "frame {frame}, channel {ch}"
            );
        }
    }
}

fn assert_media_unchanged(
    f: &Fixture,
    original: &synvelis_project::Project,
    media: &std::path::Path,
) {
    with_live(f, |p| {
        assert_eq!(p.clips, original.clips);
        assert_eq!(p.recording, original.recording);
        assert_eq!(p.assets, original.assets);
        for (id, source) in &p.sources {
            assert_eq!(source.content_digest, original.sources[id].content_digest);
            let blob = synvelis_player::open_blob_verified(media, &source.content_digest).unwrap();
            let bytes = std::fs::read(blob.path).unwrap();
            assert_eq!(
                format!("sha256:{:x}", Sha256::digest(bytes)),
                source.content_digest
            );
        }
    });
}

#[test]
#[allow(clippy::too_many_lines)] // Full actual recording/selection/PCM/Undo/reopen boundary.
fn actual_grouped_comp_adopts_two_recorded_tracks_together_with_one_undo() {
    use ruviform_ui::ipc::codes::{INVALID_PARAMS, SERVICE_ERROR};
    let dir = tmp_dir("grouped-comp");
    let bundle = dir.join("project");
    let media = bundle.join("media");
    let staging = dir.join("captures");
    let mut f = bundle_fixture();
    project_new(&mut f, &dir);
    let lanes = seed_tracks(&f);
    let first = capture(&mut f, lanes, &staging, 7);
    let second = capture(&mut f, lanes, &staging, 9);
    let groups: [TakeGroupId; 2] =
        std::array::from_fn(|i| group(&f, lanes[i], first[i], second[i]));
    let old: [GroupedCompMember; 2] = std::array::from_fn(|i| full_comp(&f, groups[i], first[i]));
    let new: [GroupedCompMember; 2] = std::array::from_fn(|i| full_comp(&f, groups[i], second[i]));
    for member in old {
        single(&f, member);
    }
    assert_pcm(&f, &media, 7);
    let track = with_live(&f, |p| p.lanes[&lanes[0]].track_id);
    ok(
        &mut f.rt,
        "syn.monitoring.set",
        json!({"track":track.to_tagged(),"monitor":"auto","arm":"on","input_output_ready":true}),
    );
    let initial = with_live(&f, Clone::clone);
    verify_coordinate_rejections(&initial, new, second[1]);

    // Geometry, sample rate and shared epoch are equal; the concrete
    // Session/Pass differs. This must not switch either Track.
    let bad = request(&f, [new[0], old[1]]);
    assert_rejected(&mut f, bad, INVALID_PARAMS);
    let bad = request(&f, [new[0], new[0]]);
    assert_rejected(&mut f, bad, INVALID_PARAMS);
    let mut stale = request(&f, new);
    stale["expected_revision"] = json!(revision(&f) - 1);
    assert_rejected(&mut f, stale, INVALID_PARAMS);
    let good = request(&f, new);
    // Explicitly defer this edit while a monitor session consumes the
    // old playback generation. A stop is enough; no new selection needed.
    ok(
        &mut f.rt,
        "syn.monitoring.session",
        json!({"action":"start","transport_start":0,"stop":3840,"sample_rate":RATE}),
    );
    ok(
        &mut f.rt,
        "syn.monitoring.transport",
        json!({"action":"play"}),
    );
    assert_rejected(&mut f, good.clone(), INVALID_PARAMS);
    ok(
        &mut f.rt,
        "syn.monitoring.session",
        json!({"action":"stop"}),
    );
    let digest = with_live(&f, |p| {
        p.sources[&p.recording.takes[&second[1]].source_id]
            .content_digest
            .clone()
    });
    let blob = synvelis_player::open_blob_verified(&media, &digest).unwrap();
    let path = blob.path.clone();
    drop(blob);
    let moved = dir.join("temporarily-unavailable.wav");
    std::fs::rename(&path, &moved).unwrap();
    assert_rejected(&mut f, good.clone(), SERVICE_ERROR);
    std::fs::rename(&moved, &path).unwrap();
    assert!(selected(&f, old));
    assert_pcm(&f, &media, 7);
    let before = revision(&f);
    let result = ok(&mut f.rt, ACTIVATE, good);
    assert_eq!(result["revision"], before + 1);
    assert_eq!(result["members"], 2);
    assert!(selected(&f, new));
    let mut expected = initial.clone();
    for member in new {
        expected
            .comp
            .take_groups
            .get_mut(&member.take_group_id)
            .unwrap()
            .active_comp_id = Some(member.comp_id);
    }
    assert_eq!(with_live(&f, Clone::clone), expected);
    assert_pcm(&f, &media, 9);
    assert_media_unchanged(&f, &initial, &media);
    ok(&mut f.rt, "syn.project.undo", json!({}));
    assert!(selected(&f, old));
    assert_pcm(&f, &media, 7);
    ok(&mut f.rt, "syn.project.redo", json!({}));
    assert!(selected(&f, new));
    assert_pcm(&f, &media, 9);
    ok(&mut f.rt, "syn.project.save", json!({}));
    ok(
        &mut f.rt,
        "syn.project.open",
        json!({"path":bundle.to_string_lossy()}),
    );
    assert!(selected(&f, new));
    assert_pcm(&f, &media, 9);
    assert_media_unchanged(&f, &initial, &media);
}

// Test the explicit correspondence oracle on the real captured Project.
// Each candidate still references its normal committed unchanged source;
// only the receipt coordinate differs or becomes unavailable.
fn verify_coordinate_rejections(
    original: &synvelis_project::Project,
    selected: [GroupedCompMember; 2],
    altered: TakeId,
) {
    let request = ActivateGroupedComp {
        members: selected.to_vec(),
    };
    assert_eq!(request.required_media(original).unwrap().len(), 2);
    let take = &original.recording.takes[&altered];

    let mut changed = original.clone();
    let segment = changed
        .recording
        .segments
        .get_mut(&take.segment_ids[0])
        .unwrap();
    segment.session_range = SessionRange::try_new(
        segment.session_range.start().checked_add(1).unwrap(),
        segment.session_range.end().checked_add(1).unwrap(),
    )
    .unwrap();
    assert!(request.required_media(&changed).is_err());

    let mut changed = original.clone();
    changed.recording.takes.get_mut(&altered).unwrap().state = synvelis_project::TakeState::Raw;
    assert!(request.required_media(&changed).is_err());

    // Unknown clock identity is not a usable correspondence, even
    // when every selected stream carries the same now-unavailable ID.
    let mut changed = original.clone();
    let epoch = changed.recording.streams[&take.stream_id].clock_epoch_id;
    changed.clock_epochs.remove(&epoch).unwrap();
    assert!(request.required_media(&changed).is_err());

    // A duplicated captured segment is ambiguous, even if its byte range
    // is identical. Normal single-group Comp semantics are untouched.
    let mut changed = original.clone();
    changed
        .recording
        .takes
        .get_mut(&altered)
        .unwrap()
        .segment_ids
        .push(take.segment_ids[0]);
    assert!(request.required_media(&changed).is_err());
}

fn transitioned(
    f: &Fixture,
    group_id: TakeGroupId,
    first: TakeId,
    second: TakeId,
    shape: FadeShape,
) -> GroupedCompMember {
    let comp = create_comp(f, group_id);
    let left = region(f, comp, first, project_range(0, 10), 0);
    let right = region(f, comp, second, project_range(10, 20), 250);
    apply_synvelis(
        f,
        SynvelisOp::Comp(CompOp::AddCompTransition {
            left_region_id: left,
            right_region_id: right,
            overlap_range: project_range(8, 12),
            fade_out: shape,
            fade_in: shape,
        }),
    );
    GroupedCompMember {
        take_group_id: group_id,
        comp_id: comp,
    }
}

#[test]
fn grouped_comp_requires_corresponding_extended_transition_reads_and_fades() {
    use ruviform_ui::ipc::codes::INVALID_PARAMS;
    let dir = tmp_dir("grouped-comp-transition");
    let media = dir.join("project/media");
    let staging = dir.join("captures");
    let mut f = bundle_fixture();
    project_new(&mut f, &dir);
    let lanes = seed_tracks(&f);
    let a = capture(&mut f, lanes, &staging, 17);
    let b = capture(&mut f, lanes, &staging, 19);
    let groups: [TakeGroupId; 2] = std::array::from_fn(|i| group(&f, lanes[i], a[i], b[i]));
    let good: [GroupedCompMember; 2] =
        std::array::from_fn(|i| transitioned(&f, groups[i], a[i], b[i], FadeShape::Linear));
    let wrong = transitioned(&f, groups[1], a[1], b[1], FadeShape::EqualPower);
    let bad = request(&f, [good[0], wrong]);
    assert_rejected(&mut f, bad, INVALID_PARAMS);
    let wrong_pass = transitioned(&f, groups[1], b[1], a[1], FadeShape::Linear);
    let bad = request(&f, [good[0], wrong_pass]);
    assert_rejected(&mut f, bad, INVALID_PARAMS);
    let req = request(&f, good);
    ok(&mut f.rt, ACTIVATE, req);
    let together = actual_pcm(&f, &media);
    // Existing single-group API remains unchanged. Compare the exact actual
    // graph for the same intended crossfade after two independent adopts.
    ok(&mut f.rt, "syn.project.undo", json!({}));
    assert!(!selected(&f, good));
    for member in good {
        single(&f, member);
    }
    let individual = actual_pcm(&f, &media);
    assert_eq!(together, individual);
    assert_pcm_regions(&individual, 17, 19);
}

fn assert_pcm_regions(pcm: &[Vec<f32>], first: u32, second: u32) {
    for (ch, plane) in pcm.iter().enumerate() {
        let ch = u32::try_from(ch).unwrap();
        for (frame, sample) in plane.iter().enumerate() {
            let seed = if frame < 200 {
                first
            } else if (300..500).contains(&frame) {
                second
            } else {
                continue;
            };
            let pcm = MockPcm { seed };
            let frame = u64::try_from(frame).unwrap();
            let expected = pcm.sample(frame, ch) + pcm.sample(frame, ch + 2);
            assert_eq!(sample.to_bits(), expected.to_bits());
        }
    }
}

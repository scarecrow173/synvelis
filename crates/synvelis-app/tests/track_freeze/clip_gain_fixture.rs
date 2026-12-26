//! Shared fixture and independent sample oracle for simulated and native Clip Gain tests.
use super::*;
use synvelis_project::{
    ModulationAssignmentId, MusicalDuration, MusicalTick, SourceId, control::clip_gain::target_of,
};

pub(super) fn musical_clip(
    session: &mut ProjectSession,
    name: &str,
    source_id: SourceId,
    tick: i64,
) -> synvelis_project::ClipId {
    op(session, ProjectOp::AddTrack { name: name.into() });
    let track_id = *session.project().tracks.keys().last().unwrap();
    if session.project().routing.strip_of_track(track_id).is_none() {
        op(session, ProjectOp::AddTrackStrip { track_id });
    }
    op(session, ProjectOp::AddLane { track_id });
    let lane_id = *session.project().tracks[&track_id].lane_ids.last().unwrap();
    op(
        session,
        ProjectOp::AddClip {
            lane_id,
            source_id,
            placement: ClipPlacement {
                anchor: TimeAnchor::Musical(MusicalTick::new(tick)),
                extent: ClipExtent::Musical(MusicalDuration::new(8).unwrap()),
            },
            playback: ClipPlayback {
                mapping: PlaybackMapping::Natural,
                source_region: SourceRange::try_new(
                    SourceFrame::new(5).unwrap(),
                    SourceFrame::new(205).unwrap(),
                )
                .unwrap(),
            },
        },
    );
    *session.project().clips.keys().last().unwrap()
}

#[derive(Clone, Copy)]
pub(super) enum Oracle {
    Unity,
    Original,
    Edited,
}

pub(super) fn fixture_pcm(oracle: Oracle) -> Vec<Vec<f32>> {
    (0..2)
        .map(|channel| {
            (0..640)
                .map(|frame| {
                    if (100..300).contains(&frame) {
                        let local = frame - 100;
                        let high = local / 50 % 2 == 1;
                        let amplitude = match (high, oracle) {
                            (false, _) | (_, Oracle::Unity) => 1.0_f32,
                            (true, Oracle::Edited) if !(48..52).contains(&local) => 0.75_f32,
                            _ => 0.5_f32,
                        };
                        fixture_sample_f32(channel, 5 + local) * amplitude
                    } else if (400..600).contains(&frame) {
                        fixture_sample_f32(channel, 5 + frame - 400)
                    } else {
                        0.0
                    }
                })
                .collect()
        })
        .collect()
}

pub(super) fn assert_pcm(actual: &SessionRoutingEngine, oracle: Oracle) {
    actual.with_probe_bridge(|bridge| bridge.engine_mut().seek(0));
    let pcm = actual.run(10, PumpPolicy::Every(1)).unwrap().pcm;
    let expected = fixture_pcm(oracle);
    assert_eq!(pcm.len(), 2);
    for (channel, (found, wanted)) in pcm.iter().zip(expected).enumerate() {
        assert_eq!(found.len(), wanted.len());
        for (frame, (found, wanted)) in found.iter().zip(wanted).enumerate() {
            assert_eq!(found.to_bits(), wanted.to_bits(), "{channel}/{frame}");
        }
    }
}

pub(super) fn revision(engine: &SessionRoutingEngine) -> synvelis_project::ProjectRevision {
    engine
        .source_map()
        .expect("actual current published graph")
        .project_revision
}

pub(super) fn fresh_after_mounted_save(
    bundle: &std::path::Path,
    media: &std::path::Path,
    root: &std::path::Path,
    clip: synvelis_project::ClipId,
    other: synvelis_project::ClipId,
    source: SourceId,
) {
    let mut fresh = SynvelisApp::new_with_local_bundle_imports(BackendReport::available(
        "test",
        "headless".into(),
    ));
    fresh.project_open(bundle.to_str().unwrap()).unwrap();
    let project = fresh.workspace().session().project();
    let target = target_of(project, clip).expect("mounted-created target persisted");
    assert_eq!(target_of(project, other), None);
    assert_eq!(project.clips[&clip].source_id, source);
    assert_eq!(project.clips[&other].source_id, source);
    let baked = &project.baked_automation[&target];
    assert_eq!(baked.clip_owner(), Some(clip));
    assert_eq!(baked.region().points.len(), 4);
    assert_eq!(
        baked
            .region()
            .points
            .iter()
            .map(|point| point.value.to_bits())
            .collect::<Vec<_>>(),
        [1.0_f64, 1.0, 0.5, 0.5].map(f64::to_bits)
    );
    let assignment: ModulationAssignmentId = baked.assignment();
    assert_eq!(project.control.assignments[&assignment].depth, -0.5);
    assert_eq!(
        project.control.sources[&project.control.assignments[&assignment].source].owner,
        ControlOwner::Clip(clip)
    );

    let online = engine(media.to_path_buf());
    fresh.attach_routing_engine(online.clone());
    op(
        fresh.workspace_mut().session_mut(),
        ProjectOp::SetProjectName {
            name: "verified reopened".into(),
        },
    );
    assert_pcm(&online, Oracle::Original);
    let receipt = completed(export_master_range(
        fresh.workspace().session(),
        media,
        root.join("mounted-bake.wav"),
        Some(fixture_pcm(Oracle::Original)),
        640,
    ));
    assert!(receipt.verified.reopened);
    // Independent backend check after the mounted Save: a later explicit raw
    // depth edit changes only the unfrozen local range. Do not claim a depth
    // editor UI that is outside the finite mounted surface.
    op(
        fresh.workspace_mut().session_mut(),
        ProjectOp::SetModulationAssignment {
            id: assignment,
            depth: Some(-0.25),
            enabled: None,
        },
    );
    assert_pcm(&online, Oracle::Edited);
    let receipt = completed(export_master_range(
        fresh.workspace().session(),
        media,
        root.join("mounted-bake-raw-edit.wav"),
        Some(fixture_pcm(Oracle::Edited)),
        640,
    ));
    assert!(receipt.verified.reopened);
}

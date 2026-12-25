//! Independent sample-domain oracle for the admitted Freeze V1 natural clip cut.
use super::*;
use synvelis_project::{ParameterTargetId, SourceId, TrackId};

const END: usize = 110;
const LIVE_FRAMES: usize = 128;

fn add_clips(session: &mut ProjectSession, source: SourceId) -> (TrackId, ParameterTargetId) {
    op(
        session,
        ProjectOp::AddTrack {
            name: "three windows".into(),
        },
    );
    let track = *session.project().tracks.keys().next_back().unwrap();
    if session.project().routing.strip_of_track(track).is_none() {
        op(session, ProjectOp::AddTrackStrip { track_id: track });
    }
    // Cross the first 64-frame boundary with overlap. Clip A's seven
    // negative frames must be trimmed from its read head, not moved to 0.
    for (start, length, read) in [(-7, 73, 4), (60, 20, 24), (91, 19, 46)] {
        op(session, ProjectOp::AddLane { track_id: track });
        let lane = *session.project().tracks[&track].lane_ids.last().unwrap();
        op(
            session,
            ProjectOp::AddClip {
                lane_id: lane,
                source_id: source,
                placement: ClipPlacement {
                    anchor: TimeAnchor::Absolute(MediaTimeValue::new(start, 1, 48_000).unwrap()),
                    extent: ClipExtent::Absolute(MediaDuration::new(length, 1, 48_000).unwrap()),
                },
                playback: ClipPlayback {
                    mapping: PlaybackMapping::Natural,
                    source_region: SourceRange::try_new(
                        SourceFrame::new(read).unwrap(),
                        SourceFrame::new(read + length).unwrap(),
                    )
                    .unwrap(),
                },
            },
        );
    }
    let strip = session.project().routing.strip_of_track(track).unwrap().id;
    let fader = session
        .project()
        .control
        .targets
        .values()
        .find(|target| {
            target.owner == ControlOwner::Strip(strip) && target.role == ParameterRole::Fader
        })
        .unwrap()
        .id;
    (track, fader)
}

// Expected signal from the PCM16 fixture alone, with no plan/source-map
// readback. All placements are half-open and the cut retains the silent gap.
fn expected(frames: usize, gain: f32) -> Vec<Vec<f32>> {
    (0..2)
        .map(|channel| {
            (0..frames)
                .map(|frame| {
                    let mut sum = 0.0;
                    if frame < 66 {
                        sum += fixture_sample_f32(channel, frame + 11);
                    }
                    if (60..80).contains(&frame) {
                        sum += fixture_sample_f32(channel, frame - 60 + 24);
                    }
                    if (91..110).contains(&frame) {
                        sum += fixture_sample_f32(channel, frame - 91 + 46);
                    }
                    sum * gain
                })
                .collect()
        })
        .collect()
}

fn assert_pcm(actual: &[Vec<f32>], oracle: &[Vec<f32>]) {
    assert_eq!(actual.len(), oracle.len());
    for (channel, (plane, want)) in actual.iter().zip(oracle).enumerate() {
        assert_eq!(plane.len(), want.len());
        for (frame, (got, value)) in plane.iter().zip(want).enumerate() {
            assert_eq!(
                got.to_bits(),
                value.to_bits(),
                "channel {channel} frame {frame}"
            );
        }
    }
}

fn assert_export(
    app: &SynvelisApp,
    media: &std::path::Path,
    path: PathBuf,
    gain: f32,
    content_count: usize,
    frozen: bool,
) {
    let receipt = completed(export_master_range(
        app.workspace().session(),
        media,
        path,
        Some(expected(END, gain)),
        u64::try_from(END).unwrap(),
    ));
    assert!(receipt.verified.reopened && receipt.verified.pcm_checked);
    assert_eq!(receipt.source_map.playback_bindings.len(), content_count);
    assert_eq!(receipt.frozen_sources.len(), usize::from(frozen));
}

#[test]
#[allow(clippy::too_many_lines)] // One explicit Freeze/Undo/Redo/Save/reopen lifecycle.
fn natural_multi_clip_freeze_matches_live_pcm_across_trim_overlap_and_gap() {
    let (root, bundle, mut app) = selected_bundle("natural multi clip freeze");
    let media = bundle.join("media");
    let bytes = wav_pcm16(2, 48_000, LIVE_FRAMES);
    let (original, source) = register_fixture_source(&mut app, &media, &bytes);
    let (track, fader) = add_clips(app.workspace_mut().session_mut(), source);
    let original_engine = engine(media.clone());
    app.attach_routing_engine(original_engine.clone());
    op(
        app.workspace_mut().session_mut(),
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.5,
        },
    );
    let before = app.workspace().session().project().clone();
    let revision = app.workspace().session().revision();
    assert_eq!(before.clips.len(), 3);
    assert_eq!(
        original_engine
            .source_map()
            .unwrap()
            .playback_bindings
            .len(),
        3
    );
    let plain = original_engine.run(2, PumpPolicy::Every(1)).unwrap().pcm;
    assert_pcm(&plain, &expected(LIVE_FRAMES, 0.5));
    assert_export(
        &app,
        &media,
        root.0.join("plain-multiple.wav"),
        0.5,
        3,
        false,
    );

    let job = ExportJob::new();
    let applied = app.freeze_track(track, ENGINE, &job).unwrap();
    assert_eq!(applied.revision.0, revision.0 + 1);
    let session = app.workspace().session();
    let frozen = session.project().frozen_tracks[&track].clone();
    assert_eq!(frozen.output.frames, u64::try_from(END).unwrap());
    assert_eq!(frozen.inputs.len(), 1);
    assert_eq!(frozen.artifact_source, applied.source);
    assert_eq!(session.project().clips, before.clips);
    assert_eq!(session.project().sources[&source], before.sources[&source]);
    let source_map = original_engine.source_map().unwrap();
    assert_eq!(source_map.playback_bindings.len(), 1);
    assert_eq!(
        source_map.playback_bindings[0].content,
        PlaybackContentRef::FrozenTrack(track)
    );
    let mut reader = prepare_frozen_playback(session.project(), &frozen, &media, &job.cancel)
        .unwrap()
        .into_reader()
        .unwrap();
    let mut raw = vec![vec![0.0; END]; 2];
    let mut planes: Vec<_> = raw.iter_mut().map(Vec::as_mut_slice).collect();
    assert_eq!(reader.read_planar(&mut planes, END).unwrap().frames, 110);
    assert_pcm(&raw, &expected(END, 1.0));
    assert_export(
        &app,
        &media,
        root.0.join("frozen-multiple.wav"),
        0.5,
        1,
        true,
    );

    // The Freeze transaction remains exactly one authoring edit.
    let session = app.workspace_mut().session_mut();
    assert!(session.undo().unwrap());
    assert_eq!(session.project().clips, before.clips);
    assert_eq!(session.project().routing, before.routing);
    assert_eq!(session.project().control, before.control);
    assert_eq!(session.project().sources, before.sources);
    assert_eq!(session.project().assets, before.assets);
    assert!(!session.project().frozen_tracks.contains_key(&track));
    assert_export(&app, &media, root.0.join("undo.wav"), 0.5, 3, false);
    let session = app.workspace_mut().session_mut();
    assert!(session.redo().unwrap());
    assert_eq!(session.project().frozen_tracks[&track], frozen);
    assert_export(&app, &media, root.0.join("redo.wav"), 0.5, 1, true);
    app.project_save().unwrap();
    app.project_reload().unwrap();
    assert_eq!(
        app.workspace().session().project().frozen_tracks[&track],
        frozen
    );
    let live = engine(media.clone());
    app.attach_routing_engine(live.clone());
    op(
        app.workspace_mut().session_mut(),
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.25,
        },
    );
    assert_eq!(
        app.workspace().session().project().frozen_tracks[&track],
        frozen
    );
    assert!(live.last_prepare_error().is_none());
    let mapping = live.source_map().unwrap();
    assert_eq!(mapping.playback_bindings.len(), 1);
    assert_eq!(
        mapping.playback_bindings[0].content,
        PlaybackContentRef::FrozenTrack(track)
    );
    let actual = live.run(2, PumpPolicy::Every(1)).unwrap().pcm;
    assert_pcm(&actual, &expected(LIVE_FRAMES, 0.25));
    assert_export(&app, &media, root.0.join("reopened.wav"), 0.25, 1, true);
    assert_eq!(fs::read(original).unwrap(), bytes);
}

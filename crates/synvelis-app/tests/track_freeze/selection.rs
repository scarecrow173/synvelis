use super::*;
use synvelis_player::error::ResolveError;
use synvelis_project::{PluginRef, ProcessorBinding};
use synvelis_render::track_freeze::{FreezeError, FreezeIntent, FreezeStageError};

#[path = "../../../synvelis-project/tests/fixtures/freeze_track.rs"]
mod oracle;

fn check_pcm(engine: &SessionRoutingEngine, content: PlaybackContentRef, gain: f32) {
    let map = engine.source_map().unwrap();
    assert_eq!(map.playback_bindings.len(), 1);
    assert_eq!(map.playback_bindings[0].content, content);
    assert_eq!(
        engine.receipt().unwrap().state,
        RoutingActivationState::Published {
            project_revision: map.project_revision,
            generation: map.generation,
        }
    );
    engine.with_probe_bridge(|bridge| bridge.engine_mut().seek(0));
    let pcm = engine.run(2, PumpPolicy::Every(1)).unwrap().pcm;
    assert!(matches!(
        engine.receipt().unwrap().state,
        RoutingActivationState::Active { project_revision, generation, .. }
            if project_revision == map.project_revision && generation == map.generation
    ));
    assert_eq!(pcm.len(), 2);
    for (ch, plane) in pcm.iter().enumerate() {
        assert_eq!(plane.len(), 128);
        for (frame, sample) in plane.iter().enumerate() {
            let expected = oracle::sample(ch, frame) * gain;
            assert_eq!(
                sample.to_bits(),
                expected.to_bits(),
                "channel {ch}, frame {frame}"
            );
        }
    }
}

#[test]
fn freeze_swaps_one_pre_fader_source_and_only_the_selected_binding_can_play() {
    let (_root, bundle, mut app) = selected_bundle("freeze cut");
    let media = bundle.join("media");
    let (original, source) = register_fixture_source(&mut app, &media, &wav_pcm16(2, 48_000, 16));
    let (track, fader) =
        oracle::add_cut(app.workspace_mut().session_mut().controller_mut(), source);
    let job = ExportJob::new();
    let engine = super::engine(media.clone());
    app.attach_routing_engine(engine.clone());
    op(
        app.workspace_mut().session_mut(),
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.5,
        },
    );
    let session = app.workspace().session();
    let before = session.project().clone();
    let revision = session.revision();
    let clip = PlaybackContentRef::Clip(*before.clips.keys().next().unwrap());
    let frozen = PlaybackContentRef::FrozenTrack(track);
    check_pcm(&engine, clip, 0.5);

    let applied = app.freeze_track(track, ENGINE, &job).unwrap();
    assert_eq!(applied.revision.0, revision.0 + 1);
    let session = app.workspace_mut().session_mut();
    let binding = session.project().frozen_tracks[&track].clone();
    assert_eq!(binding.cut.revision, revision);
    assert_eq!(binding.output.frames, 66);
    assert_eq!(binding.output.pcm_sha256, oracle::raw_pcm_digest());
    assert_eq!(session.project().clips, before.clips);
    assert_eq!(session.project().control, before.control);
    assert_eq!(session.project().sources[&source], before.sources[&source]);
    check_pcm(&engine, frozen, 0.5);
    assert!(session.undo().unwrap());
    assert_eq!(session.project(), &before);
    check_pcm(&engine, clip, 0.5);
    assert!(session.redo().unwrap());
    assert_eq!(session.project().frozen_tracks[&track], binding);
    check_pcm(&engine, frozen, 0.5);
    app.project_save().unwrap();
    fs::remove_file(&original).unwrap();
    app.project_reload().unwrap();
    let engine = super::engine(media.clone());
    app.attach_routing_engine(engine.clone());
    op(
        app.workspace_mut().session_mut(),
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.25,
        },
    );
    let session = app.workspace().session();
    let revision = session.revision();
    assert_eq!(session.project().frozen_tracks[&track], binding);
    let ready = prepare_frozen_playback(session.project(), &binding, &media, &job.cancel).unwrap();
    assert_eq!(ready.missing_originals(), &[source]);
    check_pcm(&engine, frozen, 0.25);
    assert!(matches!(
        app.unfreeze_track(track, &job),
        Err(FreezeApplyError::OriginalOffline(ids)) if ids == [source]
    ));
    assert_eq!(app.workspace().session().revision(), revision);

    fs::write(&original, wav_pcm16(2, 48_000, 16)).unwrap();
    app.unfreeze_track(track, &job).unwrap();
    check_pcm(&engine, clip, 0.25);
    app.freeze_track(track, ENGINE, &job).unwrap();
    let current = app.workspace().session().project();
    let selected = &current.frozen_tracks[&track];
    assert_eq!(selected.artifact_digest, binding.artifact_digest);
    assert_ne!(selected.artifact_source, binding.artifact_source);
    check_pcm(&engine, frozen, 0.25);
    binding.validate_for(current).unwrap();
    assert!(matches!(
        prepare_frozen_playback(current, &binding, &media, &job.cancel),
        Err(ResolveError::Corrupt { .. })
    ));
    prepare_frozen_playback(current, selected, &media, &job.cancel).unwrap();
}

#[test]
fn plugin_version_edit_stales_a_staged_cut_and_both_versions_refuse_freeze() {
    let (root, bundle, mut app) = selected_bundle("freeze cut");
    let media = bundle.join("media");
    let (_, source) = register_fixture_source(&mut app, &media, &wav_pcm16(2, 48_000, 16));
    let session = app.workspace_mut().session_mut();
    let (track, _) = oracle::add_cut(session.controller_mut(), source);
    let (fx, _) = oracle::add_cut(session.controller_mut(), source);
    let strip = session.project().routing.strip_of_track(fx).unwrap().id;
    let job = ExportJob::new();
    let cancel = &job.cancel;
    let plugin = |version: &str| {
        ProcessorBinding::Resolved(PluginRef {
            descriptor: "vst3:fixture".into(),
            version: version.into(),
            capability_revision: 1,
        })
    };
    op(
        session,
        ProjectOp::InsertProcessor {
            strip_id: strip,
            index: 0,
            name: "fx".into(),
            binding: plugin("1"),
            sidechain_input: true,
        },
    );
    let processor_id = *session.project().routing.processors.keys().next().unwrap();
    // V1 refuses even a resolved insert. The other track is closed and can
    // render, but a version-only edit still invalidates its revision CAS.
    assert!(matches!(
        app.freeze_track(fx, ENGINE, &job),
        Err(FreezeApplyError::Prepare(
            FreezeError::ProcessorEvidenceRequired
        ))
    ));
    let intent = FreezeIntent::prepare(
        app.workspace().session().controller(),
        &media,
        track,
        ENGINE,
        cancel,
    )
    .unwrap();
    let mut stage = intent.stage_wav(&root.0.join("cut.wav"), cancel).unwrap();
    stage
        .verify_for(app.workspace().session().controller(), cancel)
        .unwrap();
    op(
        app.workspace_mut().session_mut(),
        ProjectOp::SetProcessorBinding {
            processor_id,
            binding: plugin("2"),
        },
    );
    let session = app.workspace().session();
    let revision = session.revision();
    let project = session.project().clone();
    assert_eq!(
        project.routing.processors[&processor_id].binding,
        plugin("2")
    );
    assert!(matches!(
        stage.detach_for(session.controller(), u64::MAX, cancel),
        Err(FreezeStageError::Intent(FreezeError::Stale))
    ));
    assert!(matches!(
        app.freeze_track(fx, ENGINE, &job),
        Err(FreezeApplyError::Prepare(
            FreezeError::ProcessorEvidenceRequired
        ))
    ));
    let session = app.workspace().session();
    assert_eq!(session.revision(), revision);
    assert_eq!(session.project(), &project);
    assert!(session.project().frozen_tracks.is_empty());
}

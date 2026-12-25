//! Real selected-bundle Freeze and ordinary post-fader Bake, on the same cut.
use super::*;
use ruviform_exec::CancellationToken;
use synvelis_project::{
    AutomationTimeScope, BeatPoint, ModulationAssignmentId, ParamMapping, ParameterTargetId,
    Polarity, ProcessorBinding, Range, SessionFrame, SourceKind, TrackId, Transform, ValueKind,
    control::bake::{BakePreviewIntent, prepare_bake},
    track_freeze::FrozenTrack,
};
use synvelis_render::track_freeze::{FreezeError, FreezeIntent};
use synvelis_workspace::EnginePort;

fn step_assignment(
    session: &mut ProjectSession,
    target: ParameterTargetId,
) -> ModulationAssignmentId {
    op(
        session,
        ProjectOp::AddModulationSource {
            owner: ControlOwner::Project,
            kind: SourceKind::StepSeq {
                values: vec![0.0, 1.0],
                step: BeatPoint::new(1, 8192).unwrap(),
            },
        },
    );
    let source = *session
        .project()
        .control
        .sources
        .keys()
        .next_back()
        .unwrap();
    op(
        session,
        ProjectOp::AddModulationAssignment {
            source,
            target,
            depth: 0.25,
            depth_source: None,
            polarity: Polarity::Bipolar,
            transform: Transform::Identity,
            enabled: true,
        },
    );
    *session
        .project()
        .control
        .assignments
        .keys()
        .next_back()
        .unwrap()
}

fn bake(
    session: &mut ProjectSession,
    target: ParameterTargetId,
    assignment: ModulationAssignmentId,
) {
    let intent = BakePreviewIntent {
        project: session.project().project_id,
        revision: session.revision(),
        target,
        assignment,
        frames: Range::try_new(
            SessionFrame::new(2).unwrap(),
            SessionFrame::new(14).unwrap(),
        )
        .unwrap(),
        sample_rate: ENGINE.sample_rate,
        max_points: 12,
    };
    let prepared = prepare_bake(intent, session.controller(), || false).unwrap();
    session.control_confirm_bake(prepared).unwrap();
}

fn add_post_control_pair(
    session: &mut ProjectSession,
    track: TrackId,
    fader: ParameterTargetId,
) -> [(ParameterTargetId, ModulationAssignmentId); 2] {
    let strip = session.project().routing.strip_of_track(track).unwrap().id;
    op(
        session,
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.5,
        },
    );
    op(
        session,
        ProjectOp::SetStripPan {
            strip_id: strip,
            pan: 0.25,
        },
    );
    let pan = session
        .project()
        .control
        .targets
        .values()
        .find(|target| {
            target.owner == ControlOwner::Strip(strip) && target.role == ParameterRole::Pan
        })
        .unwrap()
        .id;
    [
        (fader, step_assignment(session, fader)),
        (pan, step_assignment(session, pan)),
    ]
}

fn original_stage(
    session: &ProjectSession,
    media: &std::path::Path,
    path: &std::path::Path,
    track: TrackId,
    source: synvelis_project::SourceId,
) -> FrozenTrack {
    let cancel = CancellationToken::new();
    let intent =
        FreezeIntent::prepare(session.controller(), media, track, ENGINE, &cancel).unwrap();
    let mut stage = intent.stage_wav(path, &cancel).unwrap();
    stage
        .detach_for(session.controller(), 1024 * 1024, &cancel)
        .unwrap()
        .frozen_binding(source)
}

// Independent absolute frame oracle, with both sub-range boundaries inside
// the real source and changing gains on both sides. No product EvalPlan used.
fn expected_post() -> Vec<Vec<f32>> {
    (0..2)
        .map(|channel| {
            (0..16)
                .map(|frame| {
                    let high = (frame * 8192 / 24_000) % 2 == 1;
                    let gain = if high { 0.75_f32 } else { 0.5_f32 };
                    let angle = if high {
                        std::f32::consts::FRAC_PI_4
                    } else {
                        std::f32::consts::FRAC_PI_2 * 0.25
                    };
                    let pan = if channel == 0 {
                        angle.cos()
                    } else {
                        angle.sin()
                    };
                    fixture_sample_f32(channel, frame) * (gain * pan)
                })
                .collect()
        })
        .collect()
}

fn check_live(
    session: &ProjectSession,
    media: &std::path::Path,
    expected: &[Vec<f32>],
    content: PlaybackContentRef,
) {
    // Same production EnginePort/owner notification, but a new runtime for
    // the absolute frame-zero comparison (no cosmetic revision to alter Undo).
    let mut routing = engine(media.to_owned());
    routing.on_project_revision_for_owner(
        session.project(),
        session.revision(),
        &session.controller().baseline_identity(),
    );
    assert!(
        routing.last_prepare_error().is_none(),
        "{:?}",
        routing.last_prepare_error()
    );
    let pcm = routing.run(1, PumpPolicy::Every(1)).unwrap().pcm;
    assert!(matches!(
        routing.receipt().unwrap().state,
        RoutingActivationState::Active { .. }
    ));
    let map = routing.source_map().unwrap();
    assert_eq!(map.playback_bindings.len(), 1);
    assert_eq!(map.playback_bindings[0].content, content);
    assert_eq!(pcm.len(), 2);
    for (actual, expected) in pcm.iter().zip(expected) {
        assert_eq!(
            actual[..16].iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
            expected.iter().map(|x| x.to_bits()).collect::<Vec<_>>()
        );
        assert!(actual[16..].iter().all(|&x| x == 0.0));
    }
}

fn check_paths(
    session: &ProjectSession,
    media: &std::path::Path,
    path: PathBuf,
    expected: &[Vec<f32>],
    content: PlaybackContentRef,
) -> Box<ExportReceipt> {
    check_live(session, media, expected, content);
    let receipt = completed(export_master(session, media, path, Some(expected.to_vec())));
    assert!(receipt.verified.pcm_checked && receipt.verified.reopened);
    assert_eq!(receipt.source_map.playback_bindings.len(), 1);
    assert_eq!(receipt.source_map.playback_bindings[0].content, content);
    receipt
}

#[test]
#[allow(clippy::too_many_lines)] // One real edit/Freeze/Undo/Redo/save/reopen lifecycle.
fn baked_post_fader_pan_freeze_retains_raw_pcm_and_live_post_automation() {
    let (root, bundle, mut app) = selected_bundle("baked freeze");
    let media = bundle.join("media");
    let original_bytes = wav_pcm16(2, 48_000, 32);
    let (original, source) = register_fixture_source(&mut app, &media, &original_bytes);
    let (track, clip, fader) = plain_track(app.workspace_mut().session_mut(), "source", source);
    let session = app.workspace_mut().session_mut();
    let controls = add_post_control_pair(session, track, fader);
    let expected = expected_post();
    let reference = original_stage(
        session,
        &media,
        &root.0.join("stage-before.wav"),
        track,
        source,
    );
    check_paths(
        session,
        &media,
        root.0.join("before-bake.wav"),
        &expected,
        PlaybackContentRef::Clip(clip),
    );

    for (target, assignment) in controls {
        bake(session, target, assignment);
    }
    let before = session.project().clone();
    let revision = session.revision();
    assert_eq!(before.baked_automation.len(), 2);
    check_paths(
        session,
        &media,
        root.0.join("before-freeze.wav"),
        &expected,
        PlaybackContentRef::Clip(clip),
    );
    let staged = original_stage(
        session,
        &media,
        &root.0.join("stage-baked.wav"),
        track,
        source,
    );
    assert_eq!(staged.output, reference.output);
    assert_eq!(staged.authoring, reference.authoring);
    assert_eq!(staged.recipe, reference.recipe);

    app.attach_routing_engine(engine(media.clone()));
    let job = ExportJob::new();
    let applied = app.freeze_track(track, ENGINE, &job).unwrap();
    assert_eq!(applied.revision.0, revision.0 + 1);
    let session = app.workspace().session();
    let frozen = session.project().frozen_tracks[&track].clone();
    assert_eq!(frozen.output, reference.output);
    assert_eq!(frozen.authoring, reference.authoring);
    assert_eq!(frozen.recipe, reference.recipe);
    assert_eq!(session.project().control, before.control);
    assert_eq!(session.project().baked_automation, before.baked_automation);
    assert_eq!(session.project().clips, before.clips);
    assert_eq!(session.project().routing, before.routing);
    assert_eq!(session.project().sources[&source], before.sources[&source]);
    assert_eq!(fs::read(&original).unwrap(), original_bytes);
    let address = frozen.artifact_digest.to_string();
    let artifact = media
        .join("blobs/sha256")
        .join(address.strip_prefix("sha256:").unwrap());
    assert_eq!(
        ContentDigest::sha256(&fs::read(&artifact).unwrap()),
        frozen.artifact_digest
    );

    // Raw derived reader is not the post mixer: each source bit is intact.
    let mut reader = prepare_frozen_playback(session.project(), &frozen, &media, &job.cancel)
        .unwrap()
        .into_reader()
        .unwrap();
    let mut left = [0.0_f32; 16];
    let mut right = [0.0_f32; 16];
    assert_eq!(
        reader
            .read_planar(&mut [&mut left, &mut right], 16)
            .unwrap()
            .frames,
        16
    );
    for (channel, plane) in [&left, &right].into_iter().enumerate() {
        for (frame, value) in plane.iter().enumerate() {
            assert_eq!(
                value.to_bits(),
                fixture_sample_f32(channel, frame).to_bits()
            );
        }
    }

    check_paths(
        session,
        &media,
        root.0.join("after-freeze.wav"),
        &expected,
        PlaybackContentRef::FrozenTrack(track),
    );
    let session = app.workspace_mut().session_mut();
    assert!(session.undo().unwrap());
    assert_eq!(session.project(), &before);
    check_paths(
        session,
        &media,
        root.0.join("undo.wav"),
        &expected,
        PlaybackContentRef::Clip(clip),
    );
    assert!(session.redo().unwrap());
    assert_eq!(session.project().frozen_tracks[&track], frozen);
    check_paths(
        session,
        &media,
        root.0.join("redo.wav"),
        &expected,
        PlaybackContentRef::FrozenTrack(track),
    );

    app.project_save().unwrap();
    let mut reopened = SynvelisApp::new_with_local_bundle_imports(BackendReport::available(
        "test",
        "headless".into(),
    ));
    reopened.project_open(bundle.to_str().unwrap()).unwrap();
    let session = reopened.workspace().session();
    assert_eq!(session.project().frozen_tracks[&track], frozen);
    assert_eq!(session.project().baked_automation, before.baked_automation);
    check_paths(
        session,
        &media,
        root.0.join("reopened.wav"),
        &expected,
        PlaybackContentRef::FrozenTrack(track),
    );

    fs::remove_file(&original).unwrap();
    let receipt = check_paths(
        session,
        &media,
        root.0.join("missing-original.wav"),
        &expected,
        PlaybackContentRef::FrozenTrack(track),
    );
    assert_eq!(receipt.frozen_sources.len(), 1);
    assert_eq!(receipt.frozen_sources[0].missing_originals, [source]);
    let before_refusal = session.project().clone();
    let revision = session.revision();
    assert!(
        matches!(reopened.unfreeze_track(track, &job), Err(FreezeApplyError::OriginalOffline(ids)) if ids == [source])
    );
    assert_eq!(reopened.workspace().session().project(), &before_refusal);
    assert_eq!(reopened.workspace().session().revision(), revision);
    fs::write(&original, &original_bytes).unwrap();
}

fn refused_without_mutating(app: &mut SynvelisApp, track: TrackId, media: &std::path::Path) {
    let session = app.workspace().session();
    let before = session.project().clone();
    let revision = session.revision();
    let count = fs::read_dir(media.join("blobs/sha256")).unwrap().count();
    assert!(matches!(
        app.freeze_track(track, ENGINE, &ExportJob::new()),
        Err(FreezeApplyError::Prepare(
            FreezeError::BakedControlEvidenceRequired
        ))
    ));
    assert_eq!(app.workspace().session().project(), &before);
    assert_eq!(app.workspace().session().revision(), revision);
    assert_eq!(
        fs::read_dir(media.join("blobs/sha256")).unwrap().count(),
        count
    );
}

#[test]
fn bake_on_other_strip_generic_or_processor_graph_keeps_typed_freeze_refusal() {
    let (_root, bundle, mut app) = selected_bundle("refuse bake");
    let media = bundle.join("media");
    let (_, source) = register_fixture_source(&mut app, &media, &wav_pcm16(2, 48_000, 32));
    let (track, _, fader) = plain_track(app.workspace_mut().session_mut(), "selected", source);
    let session = app.workspace_mut().session_mut();
    let master = ParameterTargetId::new(synvelis_project::MASTER_FADER_RAW);
    let a = step_assignment(session, master);
    bake(session, master, a);
    refused_without_mutating(&mut app, track, &media);
    let session = app.workspace_mut().session_mut();
    assert!(session.undo().unwrap());

    op(
        session,
        ProjectOp::AddParameterTarget {
            name: "other control".into(),
            owner: ControlOwner::Project,
            role: ParameterRole::Generic,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: None,
            base: 0.25,
        },
    );
    let target = session
        .project()
        .control
        .targets
        .values()
        .find(|t| t.name == "other control")
        .unwrap()
        .id;
    let a = step_assignment(session, target);
    bake(session, target, a);
    refused_without_mutating(&mut app, track, &media);
    let session = app.workspace_mut().session_mut();
    assert!(session.undo().unwrap());

    let a = step_assignment(session, fader);
    bake(session, fader, a);
    let strip_id = session.project().routing.buses[&session.project().routing.master].strip;
    op(
        session,
        ProjectOp::InsertProcessor {
            strip_id,
            index: 0,
            name: "Unqualified insert".into(),
            binding: ProcessorBinding::Unresolved {
                descriptor: "unqualified".into(),
            },
            sidechain_input: false,
        },
    );
    refused_without_mutating(&mut app, track, &media);
}

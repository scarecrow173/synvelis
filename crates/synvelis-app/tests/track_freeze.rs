//! Real selected-bundle freeze stage, CAS publication and explicit edit.
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use ruviform_audio_core::SampleFormat;
use ruviform_io_file::DurabilityEvidence;
use ruviform_ui::BackendReport;
use synvelis_app::engine::FrozenReadiness;
use synvelis_app::freeze_track::FreezeApplyError;
use synvelis_app::{SessionEngineConfig, SessionRoutingEngine, SynvelisApp};
use synvelis_library::{BlobRetainReason, DirectorySync, ImportStore, gc_orphans_scoped};
use synvelis_player::fixture::{fixture_sample_f32, wav_pcm16};
use synvelis_player::freeze_wav::prepare_frozen_playback;
use synvelis_player::{EngineConfig, PumpPolicy};
use synvelis_project::{
    ClipExtent, ClipPlacement, ClipPlayback, ContentDigest, ControlOwner, DirectoryBundleStore,
    MediaDuration, MediaTimeValue, ParameterRole, PlaybackContentRef, PlaybackMapping, ProjectOp,
    RoutingActivationState, SourceFrame, SourceRange, SourceState, TimeAnchor,
};
use synvelis_render::{
    ExportJob, ExportOutcome, ExportReceipt, ExportRequest, OfflineRenderSupport, OutputHooks,
    RenderSnapshot, TailPolicy, export,
};
use synvelis_workspace::ProjectSession;

const ENGINE: EngineConfig = EngineConfig {
    sample_rate: 48_000,
    channels: 2,
    block_frames: 64,
};

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
static NEXT: AtomicU64 = AtomicU64::new(0);

fn op(session: &mut ProjectSession, op: ProjectOp) {
    session.apply(op, session.revision()).unwrap();
}

fn engine(media: PathBuf) -> SessionRoutingEngine {
    SessionRoutingEngine::new(SessionEngineConfig {
        media_root: media,
        engine: ENGINE,
        prefetch: ruviform_media_reader::PrefetchConfig {
            channels: 2,
            sample_rate: 48_000,
            block_frames: 64,
            block_count: 8,
        },
        budget: synvelis_project::BuildBudget {
            max_nodes: 4096,
            max_connections: 16384,
            max_frames: 64,
        },
        mode: synvelis_project::BuildMode::Realtime,
        runtime_instance: synvelis_project::RuntimeInstanceId(1),
        device_clock_epoch: synvelis_project::RuntimeClockEpochRef(1),
        engine_config_generation: 1,
    })
}

fn export_master(
    session: &ProjectSession,
    media: &std::path::Path,
    path: PathBuf,
    oracle: Option<Vec<Vec<f32>>>,
) -> ExportOutcome {
    export_master_range(session, media, path, oracle, 16)
}

fn export_master_range(
    session: &ProjectSession,
    media: &std::path::Path,
    path: PathBuf,
    oracle: Option<Vec<Vec<f32>>>,
    range_end: u64,
) -> ExportOutcome {
    let snapshot = RenderSnapshot::freeze(session.controller(), media);
    let request = ExportRequest {
        engine: ENGINE,
        range_start: 0,
        range_end,
        tail: Some(TailPolicy::None),
        preroll: 0,
        destination: path,
        replace_existing: true,
        wire_format: SampleFormat::F32,
        inserts: Vec::new(),
        max_block: 64,
        clip_support: OfflineRenderSupport::Verified,
        plugin_state: None,
    };
    let hooks = OutputHooks {
        expect_pcm: oracle.map(|expected| {
            Box::new(move |planes: &[Vec<f32>]| {
                planes.len() == expected.len()
                    && planes.iter().zip(&expected).all(|(got, want)| {
                        got.len() == want.len()
                            && got
                                .iter()
                                .zip(want)
                                .all(|(a, b)| a.to_bits() == b.to_bits())
                    })
            }) as synvelis_render::PcmExpect
        }),
        ..OutputHooks::default()
    };
    export(&snapshot, &request, hooks, &ExportJob::new())
}

fn completed(outcome: ExportOutcome) -> Box<ExportReceipt> {
    match outcome {
        ExportOutcome::Completed { receipt } => receipt,
        other => panic!("offline frozen source was not published: {other:?}"),
    }
}

fn selected_bundle(label: &str) -> (Scratch, PathBuf, SynvelisApp) {
    let root = Scratch(synvelis_test_support::test_tmp_dir().join(format!(
        "synvelis-verified-track-freeze-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    // Exports are external delivery files, not unknown bundle roots.
    let bundle = root.0.join("project");
    let mut app = SynvelisApp::new_with_local_bundle_imports(BackendReport::available(
        "test",
        "headless".into(),
    ));
    app.project_new(bundle.to_str().unwrap(), Some(label))
        .unwrap();

    (root, bundle, app)
}

fn register_fixture_source(
    app: &mut SynvelisApp,
    media: &std::path::Path,
    bytes: &[u8],
) -> (PathBuf, synvelis_project::SourceId) {
    let digest = ContentDigest::sha256(bytes).to_string();
    let original = media
        .join("blobs/sha256")
        .join(digest.strip_prefix("sha256:").unwrap());
    fs::create_dir_all(original.parent().unwrap()).unwrap();
    fs::write(&original, bytes).unwrap();
    let session = app.workspace_mut().session_mut();
    op(
        session,
        ProjectOp::RegisterAsset {
            digest: digest.clone(),
        },
    );
    let asset = *session.project().assets.keys().next_back().unwrap();
    op(
        session,
        ProjectOp::RegisterSource {
            asset_id: asset,
            content_digest: digest,
        },
    );
    let source = *session.project().sources.keys().next_back().unwrap();
    op(
        session,
        ProjectOp::SetSourceState {
            source_id: source,
            state: SourceState::Verified,
        },
    );
    (original, source)
}

fn plain_track(
    session: &mut ProjectSession,
    name: &str,
    source: synvelis_project::SourceId,
) -> (
    synvelis_project::TrackId,
    synvelis_project::ClipId,
    synvelis_project::ParameterTargetId,
) {
    op(session, ProjectOp::AddTrack { name: name.into() });
    let track = *session.project().tracks.keys().next_back().unwrap();
    if session.project().routing.strip_of_track(track).is_none() {
        op(session, ProjectOp::AddTrackStrip { track_id: track });
    }
    op(session, ProjectOp::AddLane { track_id: track });
    let lane = *session.project().tracks[&track].lane_ids.last().unwrap();
    op(
        session,
        ProjectOp::AddClip {
            lane_id: lane,
            source_id: source,
            placement: ClipPlacement {
                anchor: TimeAnchor::Absolute(MediaTimeValue::new(0, 1, 48_000).unwrap()),
                extent: ClipExtent::Absolute(MediaDuration::new(16, 1, 48_000).unwrap()),
            },
            playback: ClipPlayback {
                mapping: PlaybackMapping::Natural,
                source_region: SourceRange::try_new(
                    SourceFrame::new(0).unwrap(),
                    SourceFrame::new(16).unwrap(),
                )
                .unwrap(),
            },
        },
    );
    let clip = *session.project().clips.keys().next_back().unwrap();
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
    (track, clip, fader)
}

#[test]
#[allow(clippy::too_many_lines)] // One end-to-end lifecycle, with non-destructive refusals.
fn freeze_adopts_verified_media_and_rejects_missing_original_restoration_without_edit() {
    let (root, bundle, mut app) = selected_bundle("freeze original");
    let media = bundle.join("media");
    let bytes = wav_pcm16(2, 48_000, 32);
    let (original, source) = register_fixture_source(&mut app, &media, &bytes);
    let (track, clip, fader) = plain_track(app.workspace_mut().session_mut(), "source", source);
    // Establish the unfrozen product's actual graph signal independently
    // of any freeze output. The existing fixture has nonzero samples in
    // both channels; the subsequent same cut must apply the fader once.
    let original_engine = engine(media.clone());
    app.attach_routing_engine(original_engine.clone());
    op(
        app.workspace_mut().session_mut(),
        ProjectOp::SetProjectName {
            name: "before freeze".into(),
        },
    );
    let plain = original_engine.run(1, PumpPolicy::Every(1)).unwrap().pcm;
    assert_eq!(plain.len(), 2);
    assert!(
        plain
            .iter()
            .all(|plane| plane[..16].iter().any(|&x| x != 0.0))
    );
    let plain_cut: Vec<Vec<f32>> = plain.iter().map(|plane| plane[..16].to_vec()).collect();
    let plain_receipt = completed(export_master(
        app.workspace().session(),
        &media,
        root.0.join("plain.wav"),
        Some(plain_cut.clone()),
    ));
    assert!(plain_receipt.verified.pcm_checked);
    assert_eq!(plain_receipt.frozen_sources, Vec::new());
    let half_cut: Vec<Vec<f32>> = plain_cut
        .iter()
        .map(|plane| plane.iter().map(|sample| sample * 0.5).collect())
        .collect();
    // The single initial HEAD predates this freeze. Avoid creating
    // non-HEAD saved history (which deliberately blocks complete orphan GC).
    // The derived artifact must be retained by reachable redo history.
    let expected = app.workspace().session().project().clone();
    let revision = app.workspace().session().revision();

    let job = ExportJob::new();
    let applied = app.freeze_track(track, ENGINE, &job).unwrap();
    assert_eq!(applied.revision.0, revision.0 + 1);
    println!("freeze publication evidence: {:?}", applied.publication);
    assert!(applied.publication.is_some_and(|evidence| matches!(
        (evidence.durability, evidence.directory_sync),
        (
            DurabilityEvidence::FileAndDirectorySynced,
            DirectorySync::Supported
        ) | (DurabilityEvidence::FileSynced, DirectorySync::Unsupported)
    )));
    let session = app.workspace().session();
    assert_eq!(session.project().clips, expected.clips);
    assert_eq!(session.project().routing, expected.routing);
    assert_eq!(
        session.project().sources[&source],
        expected.sources[&source]
    );
    let binding = session.project().frozen_tracks[&track].clone();
    assert_eq!(binding.artifact_source, applied.source);
    assert_eq!(
        binding.inputs[&source].digest,
        ContentDigest::sha256(&bytes)
    );
    // The legacy direct-to-master graph cannot honor the track fader. It must
    // refuse this required signal before publication, not publish an empty mix.
    let project = session.project();
    let lowered = synvelis_player::lowering::lower(
        project,
        &|id| synvelis_player::resolver::canonical_format(project, id, &media).ok(),
        &ENGINE,
    );
    let mut legacy = synvelis_player::HeadlessDriver::new(ENGINE);
    assert!(matches!(
        legacy.activate(&lowered, Vec::new()),
        Err(synvelis_player::driver::ActivateError::FrozenUnavailable {
            track: rejected,
            reason: synvelis_player::lowering::FrozenSkipReason::LegacyGraphUnsupported,
        }) if rejected == track
    ));
    assert!(legacy.published_revision().is_none());
    // Different failures from a corrupt file: intact original and artifact
    // must never rescue a forged command recipe or incompatible cut.
    let mut wrong_cut = binding.clone();
    wrong_cut.cut.lowering_version += 1;
    let mut wrong_recipe = binding.clone();
    wrong_recipe.recipe = ContentDigest::sha256(b"not the verified freeze recipe");
    let mut wrong_geometry = binding.clone();
    wrong_geometry.output.channels = 1;
    for invalid in [wrong_cut, wrong_recipe, wrong_geometry] {
        let mut forged = project.clone();
        forged.frozen_tracks.insert(track, invalid.clone());
        assert!(matches!(
            prepare_frozen_playback(&forged, &invalid, &media, &job.cancel),
            Err(synvelis_player::error::ResolveError::Corrupt { .. })
        ));
    }
    let address = binding.artifact_digest.to_string();
    let derived = media
        .join("blobs/sha256")
        .join(address.strip_prefix("sha256:").unwrap());
    let artifact = fs::read(&derived).unwrap();
    assert_eq!(ContentDigest::sha256(&artifact), binding.artifact_digest);
    assert_eq!(fs::read(&original).unwrap(), bytes);

    assert_eq!(
        original_engine
            .source_map()
            .unwrap()
            .playback_bindings
            .len(),
        1
    );
    assert_eq!(
        original_engine.source_map().unwrap().playback_bindings[0].content,
        PlaybackContentRef::FrozenTrack(track)
    );
    // Real GC after undoing the one Freeze operation: the source/asset
    // no longer belong to Live, but remain reachable through redo.
    let session = app.workspace_mut().session_mut();
    assert!(session.undo().unwrap());
    assert!(!session.project().sources.contains_key(&applied.source));
    assert!(!session.project().frozen_tracks.contains_key(&track));
    let snapshots = DirectoryBundleStore::create(&bundle).unwrap();
    let import_store = ImportStore::new(bundle.join("staging"), media.clone());
    let report =
        gc_orphans_scoped(&import_store, &bundle, &snapshots, session.controller_mut()).unwrap();
    assert!(report.retained_blobs.iter().any(|(identity, reason)| {
        *identity == address && *reason == BlobRetainReason::ReferencedByHistory
    }));
    assert_eq!(fs::read(&derived).unwrap(), artifact);
    assert!(session.redo().unwrap());
    assert_eq!(session.project().frozen_tracks[&track], binding);
    // NotFound is the one admissible failure for an original. Neither
    // mismatched bytes at the same path nor an absent derived blob qualify.
    let mut wrong_original = bytes.clone();
    *wrong_original.last_mut().unwrap() ^= 1;
    fs::write(&original, &wrong_original).unwrap();
    assert!(matches!(
        prepare_frozen_playback(session.project(), &binding, &media, &job.cancel),
        Err(synvelis_player::error::ResolveError::HashMismatch { .. })
    ));
    fs::write(&original, &bytes).unwrap();
    fs::remove_file(&derived).unwrap();
    assert!(matches!(
        prepare_frozen_playback(session.project(), &binding, &media, &job.cancel),
        Err(synvelis_player::error::ResolveError::MissingMedia { .. })
    ));
    let refuse = root.0.join("missing-derived.wav");
    assert!(matches!(
        export_master(session, &media, refuse.clone(), None),
        ExportOutcome::Failed { .. }
    ));
    assert!(!refuse.exists());
    fs::write(&derived, &artifact).unwrap();
    fs::remove_file(&original).unwrap();
    let verified =
        prepare_frozen_playback(session.project(), &binding, &media, &job.cancel).unwrap();
    assert_eq!(verified.missing_originals(), &[source]);
    let mut reader = verified.into_reader().unwrap();
    let mut left = [0.0f32; 16];
    let mut right = [0.0f32; 16];
    let read = reader
        .read_planar(&mut [&mut left, &mut right], 16)
        .unwrap();
    assert_eq!(read.frames, 16);
    for (channel, plane) in [&left, &right].into_iter().enumerate() {
        for (frame, sample) in plane.iter().enumerate() {
            assert_eq!(
                sample.to_bits(),
                fixture_sample_f32(channel, frame).to_bits()
            );
        }
    }

    let before = app.workspace().session().project().clone();
    let revision = app.workspace().session().revision();
    assert!(
        matches!(app.unfreeze_track(track, &job), Err(FreezeApplyError::OriginalOffline(ids)) if ids == [source])
    );
    let session = app.workspace_mut().session_mut();
    assert!(
        session
            .apply(
                ProjectOp::SetClipMuted {
                    clip_id: clip,
                    muted: true
                },
                revision
            )
            .is_err()
    );
    assert_eq!(session.revision(), revision);
    assert_eq!(session.project(), &before);
    // The latest history entry is Freeze itself. Undo must not expose
    // offline originals, nor consume the entry on failure.
    assert!(session.undo().is_err());
    assert_eq!(session.revision(), revision);
    assert_eq!(session.project(), &before);

    // Fresh real routing adapter so the first processed block begins at
    // frame zero. The same product session publishes through EnginePort.
    let frozen_engine = engine(media.clone());
    app.attach_routing_engine(frozen_engine.clone());
    let session = app.workspace_mut().session_mut();
    op(
        session,
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.5,
        },
    );
    assert_eq!(session.project().frozen_tracks[&track], binding);
    assert!(frozen_engine.last_prepare_error().is_none());
    assert!(
        matches!(frozen_engine.frozen_readiness().get(&track), Some(FrozenReadiness::Verified(evidence))
        if evidence.missing_originals == [source] && evidence.source_id == applied.source)
    );
    let pcm = frozen_engine.run(1, PumpPolicy::Every(1)).unwrap().pcm;
    assert!(matches!(
        frozen_engine.receipt().unwrap().state,
        RoutingActivationState::Active { .. }
    ));
    assert_eq!(
        frozen_engine.source_map().unwrap().playback_bindings.len(),
        1
    );
    assert_eq!(
        frozen_engine.source_map().unwrap().playback_bindings[0].content,
        PlaybackContentRef::FrozenTrack(track)
    );
    for (got, expected) in pcm.iter().zip(&half_cut) {
        assert_eq!(
            got[..16].iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
            expected.iter().map(|x| x.to_bits()).collect::<Vec<_>>()
        );
        assert!(got[16..].iter().all(|&x| x == 0.0));
    }
    // Fader history is not a restoration of originals.
    assert!(session.undo().unwrap());
    assert_eq!(session.project().frozen_tracks[&track], binding);
    assert!(session.redo().unwrap());
    let output = root.0.join("frozen.wav");
    let receipt = completed(export_master(
        session,
        &media,
        output.clone(),
        Some(half_cut.clone()),
    ));
    assert!(receipt.verified.reopened && receipt.verified.pcm_checked);
    assert_eq!(receipt.frozen_sources.len(), 1);
    assert_eq!(receipt.frozen_sources[0].missing_originals, [source]);
    assert_eq!(receipt.source_map.playback_bindings.len(), 1);
    assert_eq!(
        receipt.source_map.playback_bindings[0].content,
        PlaybackContentRef::FrozenTrack(track)
    );

    app.project_save().unwrap();
    app.project_reload().unwrap();
    let session = app.workspace().session();
    let binding = session.project().frozen_tracks[&track].clone();
    assert_eq!(
        prepare_frozen_playback(session.project(), &binding, &media, &job.cancel)
            .unwrap()
            .missing_originals(),
        &[source]
    );
    let reopened = completed(export_master(
        session,
        &media,
        root.0.join("reopened.wav"),
        Some(half_cut),
    ));
    assert!(reopened.verified.pcm_checked);
    assert_eq!(reopened.frozen_sources[0].missing_originals, [source]);
    let last_good_engine = engine(media.clone());
    app.attach_routing_engine(last_good_engine.clone());
    op(
        app.workspace_mut().session_mut(),
        ProjectOp::SetProjectName {
            name: "verified after reload".into(),
        },
    );
    assert!(last_good_engine.last_prepare_error().is_none());
    last_good_engine.run(1, PumpPolicy::Every(1)).unwrap();
    let session = app.workspace().session();
    fs::write(&original, &bytes).unwrap();
    let mut corrupt = artifact.clone();
    *corrupt.last_mut().unwrap() ^= 1;
    fs::write(&derived, &corrupt).unwrap();
    assert!(prepare_frozen_playback(session.project(), &binding, &media, &job.cancel).is_err());
    let existing = fs::read(&output).unwrap();
    assert!(matches!(
        export_master(session, &media, output.clone(), None),
        ExportOutcome::Failed { .. }
    ));
    assert_eq!(fs::read(&output).unwrap(), existing);
    // A failed rebuild must leave the old accepted graph keyed to its own
    // revision. Corruption must not be reported as a new active generation.
    let last_good = last_good_engine.source_map().unwrap();
    let last_receipt = last_good_engine.receipt().unwrap();
    op(
        app.workspace_mut().session_mut(),
        ProjectOp::SetProjectName {
            name: "keep last good".into(),
        },
    );
    assert!(last_good_engine.last_prepare_error().is_some());
    assert_eq!(last_good_engine.source_map().unwrap(), last_good);
    assert_eq!(last_good_engine.receipt().unwrap(), last_receipt);
    assert_ne!(
        last_good.project_revision,
        app.workspace().session().revision()
    );
    let unavailable = engine(media.clone());
    app.attach_routing_engine(unavailable.clone());
    op(
        app.workspace_mut().session_mut(),
        ProjectOp::SetProjectName {
            name: "corrupt frozen".into(),
        },
    );
    assert!(unavailable.last_prepare_error().is_some());
    assert!(unavailable.source_map().is_none());
    assert!(matches!(
        unavailable.frozen_readiness().get(&track),
        Some(FrozenReadiness::Unavailable { .. })
    ));
    // An invalid *derived* artifact must not trap a restored exact original.
    let before_release = app.workspace().session().revision();
    let restored = app.unfreeze_track(track, &job).unwrap();
    assert_eq!(restored.0, before_release.0 + 1);
    assert!(
        !app.workspace()
            .session()
            .project()
            .frozen_tracks
            .contains_key(&track)
    );
    assert_eq!(app.workspace().session().project().clips, expected.clips);
    assert_eq!(fs::read(&original).unwrap(), bytes);

    assert_eq!(
        unavailable.source_map().unwrap().playback_bindings[0].content,
        PlaybackContentRef::Clip(clip)
    );
    let session = app.workspace_mut().session_mut();
    assert!(session.undo().is_err()); // cannot re-enter the corrupt Frozen binding
    assert_eq!(session.revision(), restored);
    fs::write(&derived, &artifact).unwrap();
    assert!(session.undo().unwrap());
    assert!(session.project().frozen_tracks.contains_key(&track));
    let history_revision = session.revision();
    fs::remove_file(&original).unwrap();
    assert!(session.redo().is_err()); // cannot restore the original while absent
    assert_eq!(session.revision(), history_revision);
    fs::write(&original, &bytes).unwrap();
    assert!(session.redo().unwrap());
    assert!(!session.project().frozen_tracks.contains_key(&track));
    let restored = session.revision();
    fs::write(&derived, &corrupt).unwrap();

    // Existing corrupt target is never replaced, and a failed Freeze
    // leaves no Project source / binding / revision change.
    let project = app.workspace().session().project().clone();
    assert!(matches!(
        app.freeze_track(track, ENGINE, &job),
        Err(FreezeApplyError::Derived(_))
    ));
    assert_eq!(app.workspace().session().revision(), restored);
    assert_eq!(app.workspace().session().project(), &project);
    assert_eq!(fs::read(&derived).unwrap(), corrupt);
    job.cancel.cancel();
    assert!(app.freeze_track(track, ENGINE, &job).is_err());
    assert_eq!(app.workspace().session().project(), &project);
}

fn assert_two_track_mix(
    receipt: &ExportReceipt,
    expected: [PlaybackContentRef; 2],
    frozen_count: usize,
) {
    assert!(receipt.verified.pcm_checked);
    assert_eq!(receipt.frozen_sources.len(), frozen_count);
    assert_eq!(receipt.source_map.playback_bindings.len(), expected.len());
    for content in expected {
        assert!(
            receipt
                .source_map
                .playback_bindings
                .iter()
                .any(|entry| entry.content == content)
        );
    }
}

// Hard-left routing avoids platform-dependent transcendental rounding. The
// second ordinary track still reaches both channels: reject a panned Master,
// an untouched Frozen strip, or pan incorrectly baked into the shared WAV.
fn assert_live_pan_after_freeze(
    app: &mut SynvelisApp,
    media: &std::path::Path,
    out: PathBuf,
    track: synvelis_project::TrackId,
    other: synvelis_project::ClipId,
) {
    let live = engine(media.to_owned());
    app.attach_routing_engine(live.clone());
    let session = app.workspace_mut().session_mut();
    let strip_id = session.project().routing.strip_of_track(track).unwrap().id;
    op(session, ProjectOp::SetStripPan { strip_id, pan: 0.0 });
    let expected: Vec<Vec<f32>> = [0.75, 0.5]
        .into_iter()
        .enumerate()
        .map(|(ch, gain)| (0..16).map(|f| fixture_sample_f32(ch, f) * gain).collect())
        .collect();
    let actual = live.run(1, PumpPolicy::Every(1)).unwrap().pcm;
    assert_eq!(actual.len(), expected.len());
    for (plane, oracle) in actual.iter().zip(&expected) {
        assert!(
            plane[..16]
                .iter()
                .zip(oracle)
                .all(|(a, b)| a.to_bits() == b.to_bits())
        );
        assert!(plane[16..].iter().all(|v| *v == 0.0));
    }
    let receipt = completed(export_master(session, media, out, Some(expected)));
    assert_two_track_mix(
        &receipt,
        [
            PlaybackContentRef::FrozenTrack(track),
            PlaybackContentRef::Clip(other),
        ],
        1,
    );
    assert!(session.undo().unwrap());
}

#[test]
fn two_tracks_freeze_independently_share_verified_bytes_and_keep_the_other_mix() {
    let (root, bundle, mut app) = selected_bundle("separate cuts");
    let media = bundle.join("media");
    let bytes = wav_pcm16(2, 48_000, 32);
    let (original, source) = register_fixture_source(&mut app, &media, &bytes);
    let session = app.workspace_mut().session_mut();
    let (a, clip_a, fader_a) = plain_track(session, "first", source);
    let (b, clip_b, fader_b) = plain_track(session, "second", source);
    app.attach_routing_engine(engine(media.clone()));
    let session = app.workspace_mut().session_mut();
    for (target, value) in [(fader_a, 0.25), (fader_b, 0.5)] {
        op(session, ProjectOp::SetParameterBase { target, value });
    }
    let oracle: Vec<Vec<f32>> = (0..2)
        .map(|ch| (0..16).map(|f| fixture_sample_f32(ch, f) * 0.75).collect())
        .collect();
    let output = root.0.join("two-tracks.wav");
    let job = ExportJob::new();
    let first = app.freeze_track(a, ENGINE, &job).unwrap();
    let session = app.workspace().session();
    let one = completed(export_master(
        session,
        &media,
        output.clone(),
        Some(oracle.clone()),
    ));
    assert_two_track_mix(
        &one,
        [
            PlaybackContentRef::FrozenTrack(a),
            PlaybackContentRef::Clip(clip_b),
        ],
        1,
    );
    assert_live_pan_after_freeze(&mut app, &media, root.0.join("pan.wav"), a, clip_b);
    let second = app.freeze_track(b, ENGINE, &job).unwrap();
    assert_ne!(first.source, second.source);
    let session = app.workspace().session();
    let released = session.project().frozen_tracks[&a].clone();
    let artifact = released.artifact_digest;
    assert_eq!(
        session.project().frozen_tracks[&b].artifact_digest,
        artifact
    );
    let both = completed(export_master(
        session,
        &media,
        output.clone(),
        Some(oracle.clone()),
    ));
    assert_two_track_mix(
        &both,
        [
            PlaybackContentRef::FrozenTrack(a),
            PlaybackContentRef::FrozenTrack(b),
        ],
        2,
    );
    app.unfreeze_track(a, &job).unwrap();
    let session = app.workspace_mut().session_mut();
    assert!(session.undo().unwrap());
    assert_eq!(session.project().frozen_tracks.len(), 2);
    assert!(session.redo().unwrap());
    assert_eq!(session.project().frozen_tracks.len(), 1);
    // Both sources and the shared WAV still exist. Only B owns a live cut.
    assert!(session.project().sources.contains_key(&first.source));
    assert!(matches!(
        prepare_frozen_playback(session.project(), &released, &media, &job.cancel),
        Err(synvelis_player::error::ResolveError::Corrupt { .. })
    ));
    let store = ImportStore::new(bundle.join("staging"), media.clone());
    let snapshots = DirectoryBundleStore::create(&bundle).unwrap();
    let gc = gc_orphans_scoped(&store, &bundle, &snapshots, session.controller_mut()).unwrap();
    assert!(
        gc.retained_blobs
            .iter()
            .any(|(id, _)| id == &artifact.to_string())
    );
    assert_eq!(fs::read(original).unwrap(), bytes);
    app.project_save().unwrap();
    app.project_reload().unwrap();
    let session = app.workspace().session();
    assert_eq!(
        session.project().frozen_tracks[&b].artifact_digest,
        artifact
    );
    assert!(!session.project().frozen_tracks.contains_key(&a));
    let remaining = completed(export_master(session, &media, output, Some(oracle)));
    assert_two_track_mix(
        &remaining,
        [
            PlaybackContentRef::Clip(clip_a),
            PlaybackContentRef::FrozenTrack(b),
        ],
        1,
    );
}

fn assert_frozen_solo_mix(
    session: &ProjectSession,
    live: &SessionRoutingEngine,
    media: &std::path::Path,
    out: PathBuf,
    gain: f32,
) -> Box<ExportReceipt> {
    let oracle: Vec<Vec<f32>> = (0..2)
        .map(|ch| (0..16).map(|f| fixture_sample_f32(ch, f) * gain).collect())
        .collect();
    let actual = live.run(1, PumpPolicy::Every(1)).unwrap().pcm;
    assert_eq!(actual.len(), oracle.len());
    for (plane, expected) in actual.iter().zip(&oracle) {
        assert!(
            plane[..16]
                .iter()
                .zip(expected)
                .all(|(a, b)| a.to_bits() == b.to_bits())
        );
        assert!(plane[16..].iter().all(|v| *v == 0.0));
    }
    completed(export_master(session, media, out, Some(oracle)))
}

#[test]
fn frozen_track_solo_safe_is_live_policy_not_a_new_raw_cut() {
    let (root, bundle, mut app) = selected_bundle("frozen solo safe");
    let media = bundle.join("media");
    let bytes = wav_pcm16(2, 48_000, 32);
    let (original, source) = register_fixture_source(&mut app, &media, &bytes);
    let session = app.workspace_mut().session_mut();
    let (a, clip_a, fader_a) = plain_track(session, "frozen", source);
    let (b, clip_b, fader_b) = plain_track(session, "solo", source);
    let strip_a = session.project().routing.strip_of_track(a).unwrap().id;
    let strip_b = session.project().routing.strip_of_track(b).unwrap().id;
    for (target, value) in [(fader_a, 0.25), (fader_b, 0.5)] {
        op(session, ProjectOp::SetParameterBase { target, value });
    }
    app.attach_routing_engine(engine(media.clone()));
    app.freeze_track(a, ENGINE, &ExportJob::new()).unwrap();
    let binding = app.workspace().session().project().frozen_tracks[&a].clone();
    let address = binding.artifact_digest.to_string();
    let derived = media
        .join("blobs/sha256")
        .join(address.strip_prefix("sha256:").unwrap());
    let raw = fs::read(&derived).unwrap();

    let live = engine(media.clone());
    app.attach_routing_engine(live.clone());
    op(
        app.workspace_mut().session_mut(),
        ProjectOp::SetStripSolo {
            strip_id: strip_b,
            soloed: true,
        },
    );
    assert_frozen_solo_mix(
        app.workspace().session(),
        &live,
        &media,
        root.0.join("solo.wav"),
        0.5,
    );

    let live = engine(media.clone());
    app.attach_routing_engine(live.clone());
    let session = app.workspace_mut().session_mut();
    let revision = session.revision();
    let result = session.apply(
        ProjectOp::SetStripSoloSafe {
            strip_id: strip_a,
            solo_safe: true,
        },
        revision,
    );
    assert!(
        result.is_ok(),
        "the v1 pre-fader cut must not freeze the post-cut Solo Safe policy: {result:?}"
    );
    assert_eq!(session.revision().0, revision.0 + 1);
    assert_eq!(session.project().frozen_tracks[&a], binding);
    let receipt = assert_frozen_solo_mix(session, &live, &media, root.0.join("safe.wav"), 0.75);
    assert_two_track_mix(
        &receipt,
        [
            PlaybackContentRef::FrozenTrack(a),
            PlaybackContentRef::Clip(clip_b),
        ],
        1,
    );
    assert!(
        !receipt
            .source_map
            .playback_bindings
            .iter()
            .any(|entry| entry.content == PlaybackContentRef::Clip(clip_a))
    );

    assert_frozen_solo_safe_history(&mut app, &media, &root.0, strip_a, a, &binding);
    assert_eq!(fs::read(&derived).unwrap(), raw);
    assert_eq!(fs::read(original).unwrap(), bytes);
}

fn assert_frozen_solo_safe_history(
    app: &mut SynvelisApp,
    media: &std::path::Path,
    root: &std::path::Path,
    strip_a: synvelis_project::StripId,
    track: synvelis_project::TrackId,
    binding: &synvelis_project::track_freeze::FrozenTrack,
) {
    // Explicit mute still wins over Solo Safe.
    let live = engine(media.to_owned());
    app.attach_routing_engine(live.clone());
    op(
        app.workspace_mut().session_mut(),
        ProjectOp::SetStripMute {
            strip_id: strip_a,
            muted: true,
        },
    );
    assert_frozen_solo_mix(
        app.workspace().session(),
        &live,
        media,
        root.join("muted.wav"),
        0.5,
    );
    for (label, gain, redo) in [
        ("undo-mute", 0.75, false),
        ("undo-safe", 0.5, false),
        ("redo-safe", 0.75, true),
    ] {
        let live = engine(media.to_owned());
        app.attach_routing_engine(live.clone());
        let session = app.workspace_mut().session_mut();
        assert!(if redo {
            session.redo().unwrap()
        } else {
            session.undo().unwrap()
        });
        assert_eq!(&session.project().frozen_tracks[&track], binding);
        assert_frozen_solo_mix(
            session,
            &live,
            media,
            root.join(format!("{label}.wav")),
            gain,
        );
    }
    app.project_save().unwrap();
    app.project_reload().unwrap();
    let live = engine(media.to_owned());
    app.attach_routing_engine(live.clone());
    op(
        app.workspace_mut().session_mut(),
        ProjectOp::SetProjectName {
            name: "reopened solo safe".into(),
        },
    );
    let session = app.workspace().session();
    assert_eq!(&session.project().frozen_tracks[&track], binding);
    assert!(session.project().routing.strips[&strip_a].solo_safe);
    assert_frozen_solo_mix(session, &live, media, root.join("reopened.wav"), 0.75);
}

#[path = "track_freeze/baked_controls.rs"]
mod baked_controls;

#[path = "track_freeze/multi_clip.rs"]
mod multi_clip;

#[path = "track_freeze/selection.rs"]
mod selection;

#[cfg(feature = "gpui-test")]
#[path = "track_freeze/freeze_gpui.rs"]
mod freeze_gpui;

#[cfg(feature = "gpui-test")]
#[path = "track_freeze/clip_gain_gpui.rs"]
mod clip_gain_gpui;

#[cfg(all(windows, feature = "real-os-scenario"))]
#[path = "track_freeze/freeze_real.rs"]
mod freeze_real;

#[cfg(any(feature = "gpui-test", all(windows, feature = "real-os-scenario")))]
#[path = "track_freeze/clip_gain_fixture.rs"]
mod clip_gain_fixture;

#[cfg(all(windows, feature = "real-os-scenario"))]
#[path = "track_freeze/clip_gain_real.rs"]
mod clip_gain_real;

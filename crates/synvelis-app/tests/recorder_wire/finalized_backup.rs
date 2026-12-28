//! Actual recorder -> committed canonical media -> fixed Saved
//! Directory Backup. Synthetic input only; external recovery stage excluded.
use super::*;
use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    time::{Duration, Instant},
};
use synvelis_app::{SessionEngineConfig, SessionRoutingEngine};
use synvelis_player::{EngineConfig, PumpPolicy};
use synvelis_project::{
    BuildBudget, BuildMode, Project, RecordingSessionId, SessionState, TakeState,
};
use synvelis_workspace::EnginePort;

const FRAMES: u32 = 500;
const FRAME_COUNT: usize = 500;

fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                out.insert(
                    path.strip_prefix(root).unwrap().to_owned(),
                    fs::read(path).unwrap(),
                );
            }
        }
    }
    let mut result = BTreeMap::new();
    walk(root, root, &mut result);
    result
}

pub(super) fn seed(f: &Fixture) -> synvelis_project::LaneId {
    apply_project(
        f,
        ProjectOp::AddTrack {
            name: "recorded".into(),
        },
    );
    let track = with_live(f, |p| *p.tracks.keys().next_back().unwrap());
    apply_project(f, ProjectOp::AddLane { track_id: track });
    if with_live(f, |p| p.routing.strip_of_track(track).is_none()) {
        apply_project(f, ProjectOp::AddTrackStrip { track_id: track });
    }
    apply_project(
        f,
        ProjectOp::RegisterClockEpoch {
            description: "actual synthetic input".into(),
        },
    );
    with_live(f, |p| p.tracks[&track].lane_ids[0])
}

struct Recorded {
    f: Fixture,
    dir: PathBuf,
    source: PathBuf,
    stage: PathBuf,
    project: Project,
    id: RecordingSessionId,
    source_id: SourceId,
    blob: PathBuf,
    wav: Vec<u8>,
    older: PathBuf,
}

fn recorded(name: &str, channels: u32) -> Recorded {
    let dir = tmp_dir(name);
    let source = dir.join("project");
    let stage = dir.join("capture");
    let mut f = bundle_fixture();
    project_new(&mut f, &dir);
    let lane = seed(&f);
    let device = inject_device(&f, 2);
    let mut params = start_params(lane, &stage);
    params["targets"][0]["channels"] = json!(channels);
    params["streams"][0]["taps"][0]["channel_map"] = json!((0..channels).collect::<Vec<_>>());
    let started = ok(&mut f.rt, "syn.recorder.start", params);
    let id = RecordingSessionId::from_tagged(started["session_id"].as_str().unwrap()).unwrap();
    device.stream(0).lock().unwrap().deliver(FRAMES);
    ok(&mut f.rt, "syn.recorder.pump", json!({}));
    ok(&mut f.rt, "syn.recorder.stop", json!({}));
    let area = synvelis_recording::StagingArea::open(&stage, id).unwrap();
    let pcm = MockPcm { seed: 7 };
    let expected: Vec<u8> = (0..u64::from(FRAMES))
        .flat_map(|frame| (0..channels).flat_map(move |ch| pcm.sample(frame, ch).to_le_bytes()))
        .collect();
    assert_eq!(fs::read(area.media_path(0)).unwrap(), expected);
    let committed = ok(&mut f.rt, "syn.recorder.commit", json!({}));
    assert_eq!(committed["outcome"], "applied");
    let project = with_live(&f, Clone::clone);
    assert_eq!(
        project.recording.sessions[&id].state,
        SessionState::Finalized
    );
    let applied = &project.recording.applied_commits[&id];
    assert_eq!(applied.source_ids.len(), 1);
    assert_eq!(applied.take_ids.len(), 1);
    assert_eq!(applied.clip_ids.len(), 1);
    assert_eq!(
        project.recording.takes[&applied.take_ids[0]].state,
        TakeState::Verified
    );
    let source_id = applied.source_ids[0];
    let digest = &project.sources[&source_id].content_digest;
    let blob = synvelis_player::open_blob_verified(&source.join("media"), digest)
        .unwrap()
        .path;
    let wav = fs::read(&blob).unwrap();
    assert_eq!(recording_wav_pcm(&wav), expected);
    assert_eq!(*digest, format!("sha256:{:x}", Sha256::digest(&wav)));
    ok(&mut f.rt, "syn.project.save", json!({}));
    let older = {
        let s = f.svc.borrow();
        let saved = s.app().workspace().session().controller().saved().unwrap();
        source.join("snapshots").join(&saved.head)
    };
    apply_project(
        &f,
        ProjectOp::SetProjectName {
            name: "second saved boundary".into(),
        },
    );
    ok(&mut f.rt, "syn.project.save", json!({}));
    let project = with_live(&f, Clone::clone);
    Recorded {
        f,
        dir,
        source,
        stage,
        project,
        id,
        source_id,
        blob,
        wav,
        older,
    }
}

fn params(f: &mut Fixture, target: &Path) -> Value {
    let mut scope = ok(&mut f.rt, "syn.project.backup.scope", json!({}));
    assert_eq!(scope["available"], true);
    scope["destination"] = json!(target);
    scope
}

fn backup(f: &mut Fixture, params: Value) -> Result<Value, ErrorBody> {
    let id = "recording-backup";
    let mut job_id = None;
    for event in f.rt.dispatch_op(id, "syn.project.backup.directory", params) {
        if let Event::Result {
            id: result_id,
            ok,
            data,
            error,
        } = event
            && result_id == id
        {
            if !ok {
                return Err(error.unwrap());
            }
            job_id = data.and_then(|d| d["job"].as_u64());
        }
    }
    let job_id = job_id.expect("backup job");
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        for event in f.rt.poll(Some(Duration::from_millis(10))) {
            match event {
                Event::Job {
                    job,
                    state: ruviform_ui::ipc::JobState::Finished,
                    data,
                    ..
                } if job == job_id => return Ok(data.unwrap()),
                Event::Result {
                    id: result_id,
                    ok: false,
                    error,
                    ..
                } if result_id == id => return Err(error.unwrap()),
                _ => {}
            }
        }
    }
    panic!("recording backup did not return");
}

fn assert_actual_master(f: &Fixture, media: &Path) {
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
            block_count: 8,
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
        let s = f.svc.borrow();
        let session = s.app().workspace().session();
        engine.on_project_revision_for_owner(
            session.project(),
            session.revision(),
            &session.controller().baseline_identity(),
        );
    }
    let actual = engine.run(8, PumpPolicy::Every(1)).unwrap().pcm;
    assert_eq!(actual.len(), 2);
    for (ch, plane) in actual.iter().enumerate() {
        assert_eq!(plane.len(), 512);
        for (i, sample) in plane.iter().enumerate() {
            let expected = if i < FRAME_COUNT {
                MockPcm { seed: 7 }.sample(u64::try_from(i).unwrap(), u32::try_from(ch).unwrap())
            } else {
                0.0
            };
            assert_eq!(
                sample.to_bits(),
                expected.to_bits(),
                "master frame {i} channel {ch}"
            );
        }
    }
}

/// A cooperative writer guard is not authored data and is never
/// transferred to the independent backup owner. Every other file must
/// match its original bytes exactly.
fn assert_authored_copy(mut expected: BTreeMap<PathBuf, Vec<u8>>, target: &Path, receipt: &Value) {
    let guard = Path::new("media/.synvelis-import-write.guard");
    assert_eq!(expected.remove(guard), Some(Vec::new()));
    let copied = files(target);
    assert!(!copied.contains_key(guard));
    assert!(
        receipt["files"]
            .get("media/.synvelis-import-write.guard")
            .is_none()
    );
    assert_eq!(
        copied.keys().collect::<Vec<_>>(),
        expected.keys().collect::<Vec<_>>()
    );
    for (name, bytes) in expected {
        assert!(
            copied.get(&name) == Some(&bytes),
            "different copied bytes at {}",
            name.display()
        );
    }
}

pub(super) fn reopen_copy(mut f: Fixture, dir: &Path, stage: &Path, profile: &str) -> Fixture {
    let target = dir.join("backup");
    let source = dir.join("project");
    let live = with_live(&f, Clone::clone);
    let original = files(&source);
    let staging = files(stage);
    let held = dir.join("stage-held");
    fs::rename(stage, &held).unwrap();
    let request = params(&mut f, &target);
    let receipt = backup(&mut f, request).unwrap();
    assert_eq!(receipt["state"], "verified");
    assert_eq!(receipt["profile"], profile);
    assert_eq!(receipt["project_id"], live.project_id.to_tagged());
    assert_eq!(receipt["switched"], false);
    assert_eq!(with_live(&f, Clone::clone), live);
    assert_eq!(files(&source), original);
    assert_eq!(files(&held), staging);
    assert_authored_copy(original, &target, &receipt);
    drop(f);

    fs::rename(source, dir.join("source-held")).unwrap();
    let mut fresh = bundle_fixture();
    ok(&mut fresh.rt, "syn.project.open", json!({"path": target}));
    assert_eq!(with_live(&fresh, Clone::clone), live);
    fresh
}

#[test]
fn save_as_finalized_recording_reopens_actual_pcm_with_the_original_stage_offline() {
    let Recorded {
        mut f,
        dir,
        source,
        stage,
        project,
        blob,
        wav,
        ..
    } = recorded("save-as-finalized", 2);
    apply_project(
        &f,
        ProjectOp::SetProjectName {
            name: "unsaved after recording".into(),
        },
    );
    let current = with_live(&f, Clone::clone);
    let before = files(&source);
    let stage_before = files(&stage);
    let target = dir.join("fork");
    let job = save_as::begin_migration(&mut f.rt, &target);
    let verified = save_as::wait(&mut f.rt, &f.svc, job, "verified-copy");
    assert_eq!(with_live(&f, Clone::clone), current);
    assert_ne!(verified["project_id"], project.project_id.to_tagged());
    assert_eq!(verified["migrated_retirements"], 0);
    assert_eq!(
        fs::read(target.join(blob.strip_prefix(&source).unwrap())).unwrap(),
        wav
    );
    assert!(!target.join("capture").exists());
    ok(&mut f.rt, "syn.project.save_as.adopt", json!({"job":job}));
    save_as::wait(&mut f.rt, &f.svc, job, "switched");
    let mut expected = current;
    expected.project_id = serde_json::from_value(verified["project_id"].clone()).unwrap();
    assert_eq!(with_live(&f, Clone::clone), expected);
    assert_eq!(files(&source), before);
    assert_eq!(files(&stage), stage_before);
    drop(f);
    fs::rename(&source, dir.join("old-project")).unwrap();
    fs::rename(&stage, dir.join("old-stage")).unwrap();
    let mut fresh = bundle_fixture();
    ok(&mut fresh.rt, "syn.project.open", json!({"path":target}));
    assert_eq!(with_live(&fresh, Clone::clone), expected);
    assert_actual_master(&fresh, &target.join("media"));
}

fn assert_fork_refused(f: &mut Fixture, dir: &Path, reason: &str) {
    let source = dir.join("project");
    let stage = dir.join("capture");
    let target = dir.join("fork");
    let before = files(&source);
    let stage_before = files(&stage);
    let captured = with_live(f, Clone::clone);
    let scope = save_as::request(&mut f.rt, &target);
    let job = save_as::begin_migration(&mut f.rt, &target);
    let result = save_as::wait(&mut f.rt, &f.svc, job, "incomplete");
    assert_eq!(result["reason"], reason);
    assert_eq!(result["switched"], false);
    assert!(!target.exists());
    assert_eq!(save_as::request(&mut f.rt, &target), scope);
    assert_eq!(with_live(f, Clone::clone), captured);
    assert_eq!(files(&source), before);
    assert_eq!(files(&stage), stage_before);
}

#[test]
fn save_as_compares_recording_receipts_across_saved_history_and_fixed_live() {
    for all_saved in [false, true] {
        let Recorded {
            mut f,
            dir,
            source,
            older,
            id,
            ..
        } = recorded("save-as-history", 2);
        apply_project(
            &f,
            ProjectOp::SetProjectName {
                name: "unsaved after recording".into(),
            },
        );
        let replace_receipt = |path: &Path| {
            let mut snapshot: synvelis_project::SnapshotEnvelope =
                serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            let receipt = snapshot
                .project
                .recording
                .applied_commits
                .get_mut(&id)
                .unwrap();
            let other = "0123456789abcdef";
            assert_ne!(receipt.content_hash, other);
            receipt.content_hash = other.into();
            snapshot.project.validate_references().unwrap();
            fs::write(path, serde_json::to_vec(&snapshot).unwrap()).unwrap();
        };
        replace_receipt(&older);
        if all_saved {
            let head = fs::read_to_string(source.join("HEAD")).unwrap();
            replace_receipt(&source.join("snapshots").join(head.trim()));
            replace_receipt(&source.join("main.json"));
            let request = params(&mut f, &dir.join("saved-only"));
            assert_eq!(backup(&mut f, request).unwrap()["state"], "verified");
        }
        assert_fork_refused(&mut f, &dir, "conflicting-recording-history");
    }
}

#[test]
fn finalized_recording_directory_backup_reopens_actual_canonical_pcm_without_original_stage() {
    for channels in [1_u32, 2] {
        let Recorded {
            mut f,
            dir,
            source,
            stage,
            project,
            id,
            source_id,
            wav,
            ..
        } = recorded(&format!("saved-recording-backup-{channels}"), channels);
        apply_project(
            &f,
            ProjectOp::SetProjectName {
                name: "unsaved after record".into(),
            },
        );
        let current = with_live(&f, Clone::clone);
        let source_before = files(&source);
        let stage_before = files(&stage);
        let target = dir.join("backup");
        let request = params(&mut f, &target);
        let receipt = backup(&mut f, request)
            .unwrap_or_else(|e| panic!("RECORDING_BACKUP_OLD_REFUSED_FINALIZED_CANONICAL: {e:?}"));
        assert_eq!(receipt["state"], "verified");
        assert_eq!(receipt["profile"], "finalized-recording-directory/1");
        assert_eq!(receipt["project_id"], project.project_id.to_tagged());
        assert_eq!(with_live(&f, Clone::clone), current);
        assert_eq!(files(&source), source_before);
        assert_eq!(files(&stage), stage_before);
        assert_authored_copy(source_before, &target, &receipt);
        drop(f);

        // Own disposable fixture directories only, never delete user data.
        fs::rename(&source, dir.join("source-held")).unwrap();
        fs::rename(&stage, dir.join("stage-held")).unwrap();
        let mut fresh = bundle_fixture();
        ok(
            &mut fresh.rt,
            "syn.project.open",
            json!({"path":target.to_string_lossy()}),
        );
        assert_eq!(with_live(&fresh, Clone::clone), project);
        assert_eq!(
            project.recording.applied_commits[&id].source_ids,
            [source_id]
        );
        let digest = &project.sources[&source_id].content_digest;
        let media = target.join("media");
        let blob = synvelis_player::open_blob_verified(&media, digest).unwrap();
        assert_eq!(fs::read(blob.path).unwrap(), wav);
        let (mut reader, format, declared, _) =
            synvelis_player::resolver::open_verified(&project, source_id, &media).unwrap();
        assert_eq!(format.sample_rate.get(), RATE);
        assert_eq!(format.layout.channels(), channels);
        assert_eq!(
            declared,
            ruviform_media_core::Fact::Known(u64::from(FRAMES))
        );
        let mut planes = vec![vec![0.0; FRAME_COUNT]; usize::try_from(channels).unwrap()];
        let mut views: Vec<&mut [f32]> = planes.iter_mut().map(Vec::as_mut_slice).collect();
        assert_eq!(
            reader.read_planar(&mut views, FRAME_COUNT).unwrap().frames,
            FRAME_COUNT
        );
        for (ch, plane) in planes.iter().enumerate() {
            for (frame, value) in plane.iter().enumerate() {
                assert_eq!(
                    value.to_bits(),
                    MockPcm { seed: 7 }
                        .sample(u64::try_from(frame).unwrap(), u32::try_from(ch).unwrap())
                        .to_bits()
                );
            }
        }
        if channels == 2 {
            assert_actual_master(&fresh, &media);
        }
    }
}

pub(super) fn assert_refusal(
    f: &mut Fixture,
    source: &Path,
    stage: &Path,
    target: &Path,
    reason: &str,
) {
    let source_before = files(source);
    let stage_before = files(stage);
    let live = with_live(f, Clone::clone);
    let request = params(f, target);
    let error = backup(f, request).unwrap_err();
    assert_eq!(error.message, reason);
    let details = error.details.unwrap();
    assert_eq!(details["state"], "incomplete");
    assert_eq!(details["destination_created"], false);
    assert!(!target.exists());
    assert_eq!(files(source), source_before);
    assert_eq!(files(stage), stage_before);
    assert_eq!(with_live(f, Clone::clone), live);
}

/// Preserve a valid current HEAD while changing a structurally valid older
/// receipt. A matching digest in another snapshot cannot certify its claims.
pub(super) fn reject_history(
    f: &mut Fixture,
    dir: &Path,
    stage: &Path,
    reason: &str,
    change: impl FnOnce(&mut Project),
) {
    let source = dir.join("project");
    let saved = fs::read_to_string(source.join("HEAD")).unwrap();
    let history = source.join("snapshots").join(saved.trim());
    let original = fs::read(&history).unwrap();
    let mut snapshot: synvelis_project::SnapshotEnvelope =
        serde_json::from_slice(&original).unwrap();
    change(&mut snapshot.project);
    snapshot.project.validate_references().unwrap();
    apply_project(
        f,
        ProjectOp::SetProjectName {
            name: "current".into(),
        },
    );
    ok(&mut f.rt, "syn.project.save", json!({}));
    assert_ne!(fs::read_to_string(source.join("HEAD")).unwrap(), saved);
    fs::write(&history, serde_json::to_vec(&snapshot).unwrap()).unwrap();
    assert_refusal(f, &source, stage, &dir.join("rejected"), reason);
    fs::write(history, original).unwrap();
}

#[test]
fn directory_backup_rejects_conflicting_commit_receipts_for_one_saved_session() {
    let Recorded {
        mut f,
        dir,
        stage,
        id,
        ..
    } = recorded("backup-conflicting-session", 2);
    reject_history(&mut f, &dir, &stage, "conflicting-recording-history", |p| {
        let applied = p.recording.applied_commits.get_mut(&id).unwrap();
        let other = "0123456789abcdef";
        assert_ne!(applied.content_hash, other);
        applied.content_hash = other.into();
    });
    let fresh = reopen_copy(f, &dir, &stage, "finalized-recording-directory/1");
    assert_actual_master(&fresh, &dir.join("backup/media"));
}

#[test]
fn directory_backup_rejects_a_different_valid_wav_under_the_same_commit() {
    let Recorded {
        mut f,
        dir,
        stage,
        source_id,
        blob,
        mut wav,
        ..
    } = recorded("backup-conflicting-media", 2);
    let middle = wav.len() / 2;
    wav[middle] ^= 1;
    assert_ne!(
        recording_wav_pcm(&wav),
        recording_wav_pcm(&fs::read(&blob).unwrap())
    );
    let hex = format!("{:x}", Sha256::digest(&wav));
    fs::write(blob.with_file_name(&hex), &wav).unwrap();
    reject_history(&mut f, &dir, &stage, "conflicting-recording-history", |p| {
        let source = p.sources.get_mut(&source_id).unwrap();
        source.content_digest = format!("sha256:{hex}");
        p.assets
            .get_mut(&source.asset_id)
            .unwrap()
            .digest
            .clone_from(&source.content_digest);
    });
}

#[test]
fn directory_backup_reopens_recording_picture_and_native_smf_from_one_saved_history() {
    use synvelis_player::picture::PictureFollower;
    use synvelis_project::{
        ContentDigest,
        picture::{
            PictureClock, PictureEditV1, PictureItem, PictureOrigin, PictureRef, PictureReview,
        },
    };

    let Recorded {
        mut f,
        dir,
        source,
        stage,
        ..
    } = recorded("backup-media", 2);
    let video = synvelis_test_support::picture_avi::video_avi(1, 25, 4, 40_000, [0; 4]);
    let digest = ContentDigest::sha256(&video);
    let path = source
        .join("media/blobs/sha256")
        .join(format!("{:x}", Sha256::digest(&video)));
    fs::write(&path, &video).unwrap();
    apply_project(
        &f,
        ProjectOp::RegisterAsset {
            digest: digest.to_string(),
        },
    );
    let clock = PictureClock { num: 1, den: 25 };
    let picture = PictureEditV1 {
        origin: PictureOrigin::Sample {
            frame: 0,
            rate: 48_000,
        },
        sequence_clock: clock,
        items: vec![PictureItem::Clip(PictureRef {
            asset_id: with_live(&f, |p| *p.assets.keys().next_back().unwrap()),
            asset_digest: digest,
            stream_id: 0,
            source_time_base: clock,
            source_in: 0,
            duration: 4,
            source_end: 4,
            vfr: None,
        })],
    };
    {
        let mut service = f.svc.borrow_mut();
        let session = service.app_mut().workspace_mut().session_mut();
        let review = PictureReview::prepare(session.controller(), Some(picture)).unwrap();
        review.accept(session.controller_mut()).unwrap();
        session.notify_committed_change();
    }
    let smf = b"MThd\0\0\0\x06\0\0\0\x01\xe3\x50MTrk\0\0\0\x0a\0\xff\x01\x01A\x81\x70\xff\x2f\0";
    let input = dir.join("original.mid");
    fs::write(&input, smf).unwrap();
    let imported = ok(
        &mut f.rt,
        "syn.project.import_smpte_smf",
        json!({
            "path": input, "absolute_origin":{"value":0, "numerator":1, "denominator":1000},
        }),
    );
    fs::remove_file(input).unwrap();
    ok(&mut f.rt, "syn.project.save", json!({}));
    fs::write(&path, vec![0; video.len()]).unwrap();
    assert_refusal(
        &mut f,
        &source,
        &stage,
        &dir.join("corrupt"),
        "unqualified-picture-original",
    );
    fs::write(&path, &video).unwrap();
    assert_fork_refused(&mut f, &dir, "unsupported-project-profile");
    let mut fresh = reopen_copy(f, &dir, &stage, "media-saved-directory/1");
    let media = dir.join("backup/media");
    assert_actual_master(&fresh, &media);
    let inspected = ok(
        &mut fresh.rt,
        "syn.project.inspect_smpte_smf",
        json!({"import_id":imported["import_id"],"frame_rate":48_000}),
    );
    let export = dir.join("restored.mid");
    ok(
        &mut fresh.rt,
        "syn.project.export_smpte_original",
        json!({"basis":inspected["basis"], "path":export}),
    );
    assert_eq!(fs::read(export).unwrap(), smf);
    let service = fresh.svc.borrow();
    let owner = service.app().workspace().session().controller();
    let mut follower = PictureFollower::bind(owner).unwrap();
    let request = follower.request(owner, 5760, 48_000).unwrap().unwrap();
    let bytes = fs::read(dir.join("backup").join(path.strip_prefix(source).unwrap())).unwrap();
    let result = request.decode_avi(bytes, 64, &|| false).unwrap();
    follower.receive(owner, result).unwrap();
    let frame = follower.present(owner, 5760, 48_000).unwrap().unwrap();
    assert_eq!(
        frame.plane(0).unwrap().row(0).unwrap()[..4],
        [24, 7, 3, 255]
    );
}

#[test]
fn directory_backup_preserves_only_the_selected_retirement_ledger_with_recorded_media() {
    use synvelis_project::{
        ContentDigest, DirectoryBundleStore,
        store::recording_reservations::{
            MAX_LEDGER_BYTES, RECORDING_RETIREMENTS_SIDECAR, RecordingRetirementLedger,
            RetiredRecordingReservation,
        },
    };

    let Recorded {
        mut f,
        dir,
        source,
        stage,
        ..
    } = recorded("backup-recorded-retired", 2);
    apply_recording(
        &f,
        RecordingOp::CreateSession {
            name: "cancelled".into(),
        },
    );
    let session_id = with_live(&f, |p| *p.recording.sessions.keys().next_back().unwrap());
    apply_recording(&f, RecordingOp::OpenSession { session_id });
    apply_recording(&f, RecordingOp::CloseSession { session_id });
    ok(&mut f.rt, "syn.project.save", json!({}));
    let receipt = {
        let mut service = f.svc.borrow_mut();
        let owner = service
            .app_mut()
            .workspace_mut()
            .session_mut()
            .controller_mut();
        let entry = RetiredRecordingReservation::new(
            session_id,
            "1234567890abcdef".into(),
            ContentDigest::sha256(b"reservation"),
            vec![owner.draw_raw_id(), owner.draw_raw_id()],
        )
        .unwrap();
        let revision = owner.live_revision();
        DirectoryBundleStore::open_existing(&source)
            .unwrap()
            .persist_recording_retirement(owner, &source, revision, &entry)
            .unwrap()
    };
    let path = source.join(RECORDING_RETIREMENTS_SIDECAR);
    let original = fs::read(&path).unwrap();
    let mut oversized = original.clone();
    oversized.resize(MAX_LEDGER_BYTES + 1, b' ');
    fs::write(&path, oversized).unwrap();
    assert_refusal(
        &mut f,
        &source,
        &stage,
        &dir.join("too-big"),
        "metadata-limit",
    );
    let other = String::from_utf8(original.clone())
        .unwrap()
        .replace("1234567890abcdef", "abcdef1234567890");
    let alternate =
        RecordingRetirementLedger::from_bytes(other.as_bytes(), with_live(&f, |p| p.project_id))
            .unwrap();
    assert_eq!(alternate.allocator_floor(), receipt.allocator_floor);
    assert_ne!(
        alternate.entries(),
        std::slice::from_ref(&receipt.reservation)
    );
    fs::write(&path, other).unwrap();
    assert_refusal(
        &mut f,
        &source,
        &stage,
        &dir.join("alternate"),
        "retirement-ledger-changed",
    );
    fs::write(&path, &original).unwrap();
    let fresh = reopen_copy(f, &dir, &stage, "media-saved-directory/1");
    assert_eq!(
        fs::read(dir.join("backup").join(RECORDING_RETIREMENTS_SIDECAR)).unwrap(),
        original
    );
    let service = fresh.svc.borrow();
    let controller = service.app().workspace().session().controller();
    assert!(controller.recording_reservation_retired(session_id, "1234567890abcdef"));
    assert!(controller.peek_raw_id() >= receipt.allocator_floor);
    assert_actual_master(&fresh, &dir.join("backup/media"));
}

#[test]
fn directory_backup_refuses_active_stopped_and_external_only_raw_recordings() {
    let dir = tmp_dir("backup-stage-only");
    let source = dir.join("project");
    let stage = dir.join("capture");
    let mut f = bundle_fixture();
    project_new(&mut f, &dir);
    let lane = seed(&f);
    ok(&mut f.rt, "syn.project.save", json!({}));
    let device = inject_device(&f, 4);
    let mut request = start_params(lane, &stage);
    request["targets"][0]["channels"] = json!(4);
    request["streams"][0]["channels"] = json!(4);
    request["streams"][0]["taps"][0]["channel_map"] = json!([0, 1, 2, 3]);
    ok(&mut f.rt, "syn.recorder.start", request);
    let target = dir.join("refused");
    assert_refusal(&mut f, &source, &stage, &target, "uncommitted-recording");
    device.stream(0).lock().unwrap().deliver(512);
    ok(&mut f.rt, "syn.recorder.pump", json!({}));
    ok(&mut f.rt, "syn.recorder.stop", json!({}));
    assert_refusal(&mut f, &source, &stage, &target, "uncommitted-recording");
    assert_eq!(
        ok(&mut f.rt, "syn.recorder.commit", json!({}))["outcome"],
        "applied"
    );
    ok(&mut f.rt, "syn.project.save", json!({}));
    assert_refusal(
        &mut f,
        &source,
        &stage,
        &target,
        "unsupported-project-profile",
    );
}

#[test]
fn finalized_recording_directory_backup_refuses_missing_corrupt_and_historical_extent() {
    let Recorded {
        mut f,
        dir,
        source,
        stage,
        project,
        blob,
        wav,
        older,
        ..
    } = recorded("saved-recording-invalid", 2);
    let target = dir.join("refused");
    fs::remove_file(&blob).unwrap();
    assert_refusal(
        &mut f,
        &source,
        &stage,
        &target,
        "missing-or-nonregular-file",
    );
    let mut bad = wav.clone();
    let middle = bad.len() / 2;
    bad[middle] ^= 1;
    fs::write(&blob, bad).unwrap();
    assert_refusal(
        &mut f,
        &source,
        &stage,
        &target,
        "invalid-finalized-recording-profile",
    );
    fs::write(&blob, wav).unwrap();

    let original = fs::read(&older).unwrap();
    let mut historical: Value = serde_json::from_slice(&original).unwrap();
    let segment = project
        .recording
        .segments
        .keys()
        .next()
        .unwrap()
        .to_tagged();
    let row = &mut historical["project"]["recording"]["segments"][segment.as_str()];
    assert_eq!(row["source_range"]["end"], FRAMES);
    assert_eq!(row["session_range"]["end"], FRAMES);
    row["source_range"]["end"] = json!(FRAMES + 1);
    row["session_range"]["end"] = json!(FRAMES + 1);
    fs::write(&older, serde_json::to_vec(&historical).unwrap()).unwrap();
    assert_refusal(
        &mut f,
        &source,
        &stage,
        &target,
        "invalid-finalized-recording-profile",
    );
    fs::write(&older, original).unwrap();
    let request = params(&mut f, &target);
    assert_eq!(backup(&mut f, request).unwrap()["state"], "verified");
}

#[test]
fn finalized_recording_directory_backup_refuses_actual_partially_adopted_session() {
    let dir = tmp_dir("saved-recording-partial");
    let source = dir.join("project");
    let stage = dir.join("capture");
    let mut f = bundle_fixture();
    project_new(&mut f, &dir);
    let first = seed(&f);
    let track = with_live(&f, |p| p.lanes[&first].track_id);
    apply_project(&f, ProjectOp::AddLane { track_id: track });
    let second = with_live(&f, |p| *p.tracks[&track].lane_ids.last().unwrap());
    assert_ne!(first, second);
    let device = inject_device(&f, 2);
    let mut request = start_params(first, &stage);
    request["targets"] = json!([
        {"lane":first.to_tagged(),"channels":1},
        {"lane":second.to_tagged(),"channels":1},
    ]);
    request["streams"][0]["taps"] = json!([
        {"stream_index":0,"channel_map":[0]},
        {"stream_index":1,"channel_map":[1]},
    ]);
    let started = ok(&mut f.rt, "syn.recorder.start", request);
    let session = RecordingSessionId::from_tagged(started["session_id"].as_str().unwrap()).unwrap();
    device.stream(0).lock().unwrap().deliver(FRAMES);
    ok(&mut f.rt, "syn.recorder.pump", json!({}));
    assert_eq!(
        ok(&mut f.rt, "syn.recorder.stop", json!({}))["finalized"],
        2
    );
    let area = synvelis_recording::StagingArea::open(&stage, session).unwrap();

    // An ordinary publication can adopt complete streams while leaving
    // another stream in the external recovery stage. A Finalized session
    // then is not proof that all registered capture streams were adopted.
    let held = dir.join("second-finalized-held");
    fs::rename(area.finalized_path(1), &held).unwrap();
    let committed = ok(&mut f.rt, "syn.recorder.commit", json!({}));
    assert_eq!(committed["outcome"], "applied");
    fs::rename(held, area.finalized_path(1)).unwrap();
    with_live(&f, |p| {
        assert_eq!(
            p.recording.sessions[&session].state,
            SessionState::Finalized
        );
        assert_eq!(p.recording.streams.len(), 2);
        assert_eq!(p.recording.takes.len(), 1);
        assert_eq!(p.recording.applied_commits[&session].source_ids.len(), 1);
        assert_eq!(
            p.recording.takes.values().next().unwrap().state,
            TakeState::Verified
        );
    });
    ok(&mut f.rt, "syn.project.save", json!({}));
    assert_refusal(
        &mut f,
        &source,
        &stage,
        &dir.join("refused"),
        "unsupported-project-profile",
    );
}

#[test]
fn finalized_recording_profile_hashes_interleaved_pcm_bits_across_decode_chunks() {
    // Two distinct planes, including negative zero, subnormals and NaN payloads.
    let pcm: Vec<_> = (0_u32..4097)
        .flat_map(|index| [0x8000_0000 | index, 0x7fc0_0000 | index])
        .flat_map(u32::to_le_bytes)
        .collect();
    let size = u32::try_from(pcm.len()).unwrap();
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + size).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x03\0\x02\0");
    wav.extend(RATE.to_le_bytes());
    wav.extend((8 * RATE).to_le_bytes());
    wav.extend(b"\x08\0\x20\0data");
    wav.extend(size.to_le_bytes());
    wav.extend(&pcm);
    let path = tmp_dir("backup-pcm-bits").join("recording.wav");
    fs::write(&path, &wav).unwrap();
    let measured = synvelis_player::resolver::inspect_finalized_recording_wav(
        fs::File::open(path).unwrap(),
        wav.len() as u64,
        &format!("sha256:{:x}", Sha256::digest(&wav)),
        &|| false,
    )
    .unwrap();
    assert_eq!(measured.frames, 4097);
    assert_eq!(measured.sample_rate, RATE);
    assert_eq!(measured.channels, 2);
    assert_eq!(
        measured.raw_sha256,
        format!("sha256:{:x}", Sha256::digest(&pcm))
    );
}

#[test]
fn finalized_recording_profile_refuses_explicit_speaker_mask_as_classic_mono() {
    let r = recorded("saved-recording-masked-contrast", 1);
    let mut offset = 12;
    while &r.wav[offset..offset + 4] != b"fmt " {
        let size = usize::try_from(u32::from_le_bytes(
            r.wav[offset + 4..offset + 8].try_into().unwrap(),
        ))
        .unwrap();
        offset += 8 + size + (size % 2);
    }
    assert_eq!(
        u32::from_le_bytes(r.wav[offset + 4..offset + 8].try_into().unwrap()),
        16
    );
    assert_eq!(
        u16::from_le_bytes(r.wav[offset + 8..offset + 10].try_into().unwrap()),
        3
    );
    // Valid extensible float headers preserve the actual same raw PCM
    // while making a speaker-role declaration. Neither is the classic
    // maskless ordinary recording profile emitted by our publisher.
    for mask in [0x4_u32, 0x8] {
        let mut wav = r.wav.clone();
        wav[offset + 4..offset + 8].copy_from_slice(&40_u32.to_le_bytes());
        wav[offset + 8..offset + 10].copy_from_slice(&0xfffe_u16.to_le_bytes());
        let mut extension = Vec::from(22_u16.to_le_bytes());
        extension.extend_from_slice(&32_u16.to_le_bytes());
        extension.extend_from_slice(&mask.to_le_bytes());
        extension.extend_from_slice(&[
            3, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
        ]);
        assert_eq!(extension.len(), 24);
        drop(wav.splice(offset + 24..offset + 24, extension));
        let riff_size = u32::try_from(wav.len() - 8).unwrap();
        wav[4..8].copy_from_slice(&riff_size.to_le_bytes());
        assert_eq!(recording_wav_pcm(&wav), recording_wav_pcm(&r.wav));
        let path = r.dir.join(format!("explicit-mask-{mask}.wav"));
        fs::write(&path, &wav).unwrap();
        let digest = format!("sha256:{:x}", Sha256::digest(&wav));
        let error = synvelis_player::resolver::verify_finalized_recording_wav(
            fs::File::open(path).unwrap(),
            wav.len() as u64,
            &digest,
            &|| false,
        )
        .unwrap_err();
        assert!(
            matches!(error, synvelis_player::ResolveError::Corrupt { detail } if detail.contains("not a classic ordinary recording WAV"))
        );
    }
}

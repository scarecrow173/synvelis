//! Native recording batch through the real worker, journal, publisher, and
//! Project transaction; RF scripted inputs are not physical device evidence.

#[path = "native_recording_batch/measured_derivation.rs"]
mod measured_derivation;

use ruviform_audio_core::{
    AudioFormat, ChannelLayout, SampleFormat, SampleRate,
    device::{
        BufferSize, DeviceError, InputStreamConfig, SupportedBufferSize, SupportedInputFormat,
    },
};
use ruviform_audio_test::{
    backend::{
        DeviceSpec, InputSpec, ScriptedBackend, ScriptedDeviceHandle, StreamFault, StreamScript,
    },
    clock::{JitterSpec, VirtualClock, VirtualClockConfig, VirtualClockDriver},
    oracle::pcm_reference_block,
    pcm::{PcmFixture, PcmPattern, PcmScenario, PcmSegment},
};
use sha2::{Digest as _, Sha256};
use std::{fs, path::Path, sync::Arc};
use synvelis_player::native_recording::{
    NativeBatchError, adopt_native_batch, adopt_native_batch_with_root_check,
};
use synvelis_project::{
    Command, CounterIdGenerator, DirectoryBundleStore, LaneId, Project, ProjectController,
    ProjectId, ProjectOp, RecordingSessionId, Track, TrackId,
    native_recording_data::{NativeRecording, NativeRecordingObservation, NativeRecordingStatus},
    project::RecordingRegistry,
};
use synvelis_recording::{
    BufferBudget, ChannelMap, FAULT_EPOCH_DISCONTINUITY, StagingArea,
    native::inspect_native,
    native_batch::{NativeBatchManifest, NativeCaptureBatch, NativeInputSelection},
};

fn controller() -> (ProjectController, [LaneId; 2]) {
    let mut c = ProjectController::new(
        Project::new(ProjectId::new(0), "native batch"),
        Box::new(CounterIdGenerator::new(1)),
    );
    let lanes = std::array::from_fn(|i| {
        c.apply(Command {
            expected_revision: c.live_revision(),
            op: ProjectOp::AddTrack {
                name: format!("native {i}"),
            },
        })
        .unwrap();
        let track_id = *c.live().tracks.keys().last().unwrap();
        c.apply(Command {
            expected_revision: c.live_revision(),
            op: ProjectOp::AddLane { track_id },
        })
        .unwrap();
        *c.live().lanes.keys().last().unwrap()
    });
    (c, lanes)
}

fn format(rate: u32, channels: u32) -> AudioFormat {
    AudioFormat {
        sample_rate: SampleRate::new(rate).unwrap(),
        layout: if channels == 1 {
            ChannelLayout::Mono
        } else {
            ChannelLayout::Stereo
        },
        sample_format: SampleFormat::F32,
    }
}
fn clock(rate: u32, epoch: u64, offset_ticks: i64, drift_ppm: i32) -> Arc<VirtualClock> {
    Arc::new(
        VirtualClock::new(VirtualClockConfig {
            sample_rate: rate,
            epoch,
            offset_ticks,
            drift_ppm,
            jitter: JitterSpec::DISABLED,
        })
        .unwrap(),
    )
}
fn device(
    backend: &mut ScriptedBackend,
    clock: Arc<VirtualClock>,
    format: AudioFormat,
    seed: u64,
    faults: Vec<StreamFault>,
) -> (ScriptedDeviceHandle, PcmFixture) {
    let channels = format.layout.channels();
    let rate = format.sample_rate.get();
    let fixture = PcmFixture::new(
        format.sample_rate,
        u16::try_from(channels).unwrap(),
        PcmPattern::Noise {
            seed,
            amplitude: 0.5,
        },
    )
    .unwrap();
    let mut stream = StreamScript::new(200);
    stream.faults = faults;
    let handle = backend
        .add_device(DeviceSpec {
            name: format!("native {seed}"),
            id: Some(format!("native-{seed}")),
            clock: Some(clock),
            output: None,
            input: Some(InputSpec {
                default_format: format,
                supported_formats: vec![SupportedInputFormat {
                    channels,
                    min_sample_rate: rate,
                    max_sample_rate: rate,
                    buffer_size: SupportedBufferSize::Unknown,
                    sample_format: SampleFormat::F32,
                }],
                pcm: PcmScenario::new(vec![PcmSegment {
                    frame_start: 0,
                    frame_len: 16_384,
                    fixture,
                }])
                .unwrap(),
                stream,
                capture_reporting: true,
            }),
        })
        .unwrap();
    (handle, fixture)
}
fn selection(
    device: &ScriptedDeviceHandle,
    lane_id: LaneId,
    format: AudioFormat,
    max_frames: u64,
) -> NativeInputSelection<'_> {
    NativeInputSelection {
        device,
        lane_id,
        config: InputStreamConfig {
            format,
            buffer_size: BufferSize::Default,
        },
        channel_map: ChannelMap::identity(format.layout.channels()),
        max_frames,
        budget: BufferBudget {
            chunks: 8,
            chunk_frames: 256,
            spans_per_chunk: 1,
            filled_capacity: 8,
            lookahead_spans: 1,
        },
        max_block_frames: 256,
        callback_queue: 4,
    }
}
fn expected_pcm(fixture: &PcmFixture, first: u64, frames: u32, channels: u16) -> Vec<u8> {
    let planar = (0..channels)
        .map(|ch| pcm_reference_block(fixture, first, frames, ch))
        .collect::<Vec<_>>();
    let mut result = vec![];
    for i in 0..usize::try_from(frames).unwrap() {
        for ch in &planar {
            result.extend_from_slice(&ch[i].to_le_bytes());
        }
    }
    result
}
fn wav_chunks(wav: &[u8]) -> (u16, u32, &[u8]) {
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(&wav[8..12], b"WAVE");
    let mut pos = 12;
    let mut format = None;
    let mut data = None;
    while pos + 8 <= wav.len() {
        let len = usize::try_from(u32::from_le_bytes(
            wav[pos + 4..pos + 8].try_into().unwrap(),
        ))
        .unwrap();
        let chunk = &wav[pos + 8..pos + 8 + len];
        match &wav[pos..pos + 4] {
            b"fmt " => {
                format = Some((
                    u16::from_le_bytes(chunk[2..4].try_into().unwrap()),
                    u32::from_le_bytes(chunk[4..8].try_into().unwrap()),
                ));
            }
            b"data" => data = Some(chunk),
            _ => {}
        }
        pos += 8 + len + (len % 2);
    }
    let (channels, rate) = format.unwrap();
    (channels, rate, data.unwrap())
}
fn verify_source(media: &Path, observation: &NativeRecordingObservation, expected: &[u8]) {
    let digest = observation.canonical_sha256.as_deref().unwrap();
    let blob = fs::read(
        media
            .join("blobs/sha256")
            .join(digest.strip_prefix("sha256:").unwrap()),
    )
    .unwrap();
    assert_eq!(digest, format!("sha256:{:x}", Sha256::digest(&blob)));
    let (channels, rate, pcm) = wav_chunks(&blob);
    assert_eq!(usize::from(channels), observation.channel_map.len());
    assert_eq!(rate, observation.sample_rate);
    assert_eq!(pcm, expected);
    assert_eq!(
        observation.raw_sha256,
        format!("sha256:{:x}", Sha256::digest(expected))
    );
}

fn assert_reserved_ids_cannot_be_reused(
    before: &Project,
    stage: &Path,
    session: RecordingSessionId,
    media: &Path,
) {
    let selected = NativeBatchManifest::load(stage, session).unwrap();
    let stream = &selected.streams[0];
    for raw in [
        session.raw(),
        stream.stream_id.raw(),
        stream.clock.epoch.raw(),
    ] {
        // Simulate normal work after reopening the last saved pre-record
        // project. Its generator can issue a previously reserved, unadopted
        // stage ID; do not allow adoption to create a cross-domain identity.
        let mut reopened = ProjectController::new(
            before.clone(),
            Box::new(CounterIdGenerator::new(before.id_watermark)),
        );
        while reopened.peek_raw_id() < raw {
            reopened.draw_raw_id();
        }
        assert_eq!(reopened.peek_raw_id(), raw);
        reopened
            .apply(Command {
                expected_revision: reopened.live_revision(),
                op: ProjectOp::AddTrack {
                    name: "new ordinary track".into(),
                },
            })
            .unwrap();
        assert!(reopened.live().tracks.contains_key(&TrackId::new(raw)));
        let snapshot = reopened.live().clone();
        let revision = reopened.live_revision();
        assert!(matches!(
            adopt_native_batch(&mut reopened, stage, session, media),
            Err(NativeBatchError::Project(synvelis_project::Error::Validation(reason)))
                if reason.contains("native reservation collides")
        ));
        assert_eq!(reopened.live(), &snapshot);
        assert_eq!(reopened.live_revision(), revision);
    }
}

fn assert_reload_rejects_native_cross_domain_collision(
    project: &Project,
    record: &NativeRecording,
) {
    for raw in [
        record.session_id.raw(),
        record.streams[0].observation.stream_id.raw(),
        record.streams[0].observation.clock_epoch.raw(),
    ] {
        use synvelis_project::{
            InMemoryStore, ProjectRevision, ProjectStore, SCHEMA_VERSION, SnapshotEnvelope,
        };
        let mut inconsistent = project.clone();
        let track_id = TrackId::new(raw);
        inconsistent.tracks.insert(
            track_id,
            Track {
                id: track_id,
                name: "conflicting track".into(),
                lane_ids: vec![],
            },
        );
        let envelope = SnapshotEnvelope {
            schema_version: SCHEMA_VERSION,
            project_id: inconsistent.project_id,
            revision: ProjectRevision(1),
            project: inconsistent,
        };
        let mut store = InMemoryStore::new();
        store
            .save(
                &project.project_id.to_tagged(),
                envelope.revision,
                &serde_json::to_vec(&envelope).unwrap(),
            )
            .unwrap();
        let mut reopened = ProjectController::new(
            project.clone(),
            Box::new(CounterIdGenerator::new(project.id_watermark)),
        );
        assert!(matches!(reopened.load(&store),
            Err(synvelis_project::Error::Validation(reason)) if reason.contains("native reservation collides")));
        assert_eq!(reopened.live(), project);
        assert_eq!(reopened.live_revision(), ProjectRevision(0));
    }
}

// The new observation authority cannot appear in a legacy v30 envelope.
// Empty v30 data still loads byte-identically as the old projection.
fn assert_legacy_native_boundary(before: &Project, adopted: &Project) {
    use synvelis_project::{
        InMemoryStore, ProjectRevision, ProjectStore, SCHEMA_VERSION, SnapshotEnvelope,
    };
    assert_eq!(SCHEMA_VERSION, 33);
    let snapshot = |project: &Project| {
        let mut store = InMemoryStore::new();
        let envelope = SnapshotEnvelope {
            schema_version: 30,
            project_id: project.project_id,
            revision: ProjectRevision(0),
            project: project.clone(),
        };
        store
            .save(
                &project.project_id.to_tagged(),
                envelope.revision,
                &serde_json::to_vec(&envelope).unwrap(),
            )
            .unwrap();
        store
    };
    let mut reopened = ProjectController::new(
        before.clone(),
        Box::new(CounterIdGenerator::new(before.id_watermark)),
    );
    reopened.load(&snapshot(before)).unwrap();
    assert_eq!(reopened.live(), before);
    assert!(matches!(reopened.load(&snapshot(adopted)),
        Err(synvelis_project::Error::Validation(reason))
            if reason.contains("native recording observations require schema v31")));
    assert_eq!(reopened.live(), before);
}

fn assert_independent_root_and_selection_refusal(
    c: &mut ProjectController,
    stage: &Path,
    session: RecordingSessionId,
    media: &Path,
) {
    let snapshot = c.live().clone();
    let before = &snapshot;
    let revision = c.live_revision();
    let manifest = NativeBatchManifest::load(stage, session).unwrap();
    let mut other = manifest.clone();
    other.streams[0].sample_rate = 48_000;
    assert!(
        adopt_native_batch_with_root_check(c, stage, &other, media, |_, _| panic!(
            "foreign selection reached publication"
        ))
        .is_err()
    );
    let rejected =
        adopt_native_batch_with_root_check(c, stage, &manifest, media, |lease, requires_sha| {
            assert!(requires_sha && lease.covers_media_root(media));
            Err(NativeBatchError::Conflict(
                "selected bundle authority refused",
            ))
        });
    assert!(matches!(
        rejected,
        Err(NativeBatchError::Conflict(
            "selected bundle authority refused"
        ))
    ));
    assert_eq!(c.live_revision(), revision);
    assert_eq!(c.live(), before);
}

fn assert_native_observation_digest(project: &Project, recording: &NativeRecording) {
    let observations = recording
        .streams
        .iter()
        .map(|stream| &stream.observation)
        .collect::<Vec<_>>();
    // Independent SHA implementation from the test crate; the Project
    // registry uses its existing ContentDigest implementation.
    let bytes = serde_json::to_vec(&(recording.session_id, &observations)).unwrap();
    assert_eq!(
        project.recording.applied_commits[&recording.session_id].content_hash,
        format!("{:x}", Sha256::digest(bytes))
    );
}

fn assert_duplicate_session_rejected(project: &Project, record: &NativeRecording) {
    let json = serde_json::to_string(&project.recording).unwrap();
    let key = serde_json::to_string(&record.session_id).unwrap();
    let body = serde_json::to_string(record).unwrap();
    let single = format!(r#""native_recordings":{{{key}:{body}}}"#);
    let duplicate = format!(r#""native_recordings":{{{key}:{body},{key}:{body}}}"#);
    assert!(json.contains(&single));
    assert!(serde_json::from_str::<RecordingRegistry>(&json).is_ok());
    assert!(serde_json::from_str::<RecordingRegistry>(&json.replace(&single, &duplicate)).is_err());
}

struct RawBlobProbe<'a>(&'a Path);
impl synvelis_project::snapshot::BlobProbe for RawBlobProbe<'_> {
    fn probe(&self, digest: &str) -> synvelis_project::snapshot::BlobRead {
        use synvelis_project::snapshot::BlobRead;
        let Some(hex) = digest.strip_prefix("sha256:") else {
            return BlobRead::Unknown;
        };
        match fs::read(self.0.join("blobs/sha256").join(hex)) {
            Ok(bytes) if format!("sha256:{:x}", Sha256::digest(&bytes)) == digest => {
                BlobRead::Present(bytes)
            }
            _ => BlobRead::Unknown,
        }
    }
}

fn assert_native_merge_requires_typed_application(
    before: &Project,
    controller: &ProjectController,
    media: &Path,
) {
    use synvelis_project::{
        diff::{ComparisonDomain, ComparisonDomains, ComparisonIssue},
        merge::{MergeBudget, MergeInput, MergeOverall, plan_merge},
        snapshot::{SnapshotCancel, SnapshotResolver},
    };
    let base = SnapshotResolver::new()
        .capture_project(
            before,
            controller.live_revision(),
            &SnapshotCancel::new(),
            Some(&RawBlobProbe(media)),
        )
        .unwrap();
    let changed = SnapshotResolver::new()
        .capture_live(
            controller,
            controller.live_revision(),
            &SnapshotCancel::new(),
            Some(&RawBlobProbe(media)),
        )
        .unwrap();
    for (ours, theirs) in [(&changed, &base), (&base, &changed)] {
        let plan = plan_merge(&MergeInput {
            base: &base,
            ours,
            theirs,
            domains: ComparisonDomains([ComparisonDomain::Recording].into_iter().collect()),
            budget: MergeBudget::default(),
        })
        .unwrap();
        assert_ne!(plan.overall(), MergeOverall::Clean);
        assert!(plan.unresolved().iter().any(|row| matches!(&row.issue,
            ComparisonIssue::PartialProjection { domain: ComparisonDomain::Recording, detail }
            if detail == "native-recording-observation")));
    }
}

fn record_independent_pair(
    c: &mut ProjectController,
    lanes: [LaneId; 2],
    stage: &Path,
) -> (RecordingSessionId, Vec<StagingArea>, [Vec<u8>; 2]) {
    let a = format(44_100, 1);
    let b = format(48_000, 2);
    let ca = clock(44_100, 10, 10_000, 120);
    let cb = clock(48_000, 11, 70_000, -120);
    let mut backend = ScriptedBackend::new(Arc::clone(&ca));
    let (da, fa) = device(
        &mut backend,
        Arc::clone(&ca),
        a,
        41,
        vec![StreamFault::FramePosition {
            at_callback: 0,
            position: 17,
        }],
    );
    let (db, fb) = device(
        &mut backend,
        Arc::clone(&cb),
        b,
        42,
        vec![StreamFault::FramePosition {
            at_callback: 0,
            position: 31,
        }],
    );
    let mut batch = NativeCaptureBatch::open(
        c,
        stage,
        &[
            selection(&da, lanes[0], a, 501),
            selection(&db, lanes[1], b, 701),
        ],
    )
    .unwrap();
    let session = batch.manifest().session_id;
    assert!(batch.start().unwrap().iter().all(Result::is_ok));
    let (mut ta, mut tb) = (VirtualClockDriver::new(ca), VirtualClockDriver::new(cb));
    for _ in 0..4 {
        let r = da.pump_input_next().unwrap();
        ta.advance_frames(u64::from(r.frames));
        batch.pump();
        let r = db.pump_input_next().unwrap();
        tb.advance_frames(u64::from(r.frames));
        batch.pump();
    }
    assert!(batch.stop().unwrap().iter().all(Result::is_ok));
    let selection = NativeBatchManifest::load(stage, session).unwrap();
    let areas = selection.areas(stage).unwrap();
    let expected = [expected_pcm(&fa, 17, 501, 1), expected_pcm(&fb, 31, 701, 2)];
    for (area, bytes) in areas.iter().zip(&expected) {
        let index = area.manifest.streams[0].stream_index;
        assert_eq!(fs::read(area.media_path(index)).unwrap(), *bytes);
    }
    (session, areas, expected)
}

#[test]
fn independent_native_batch_commit_undo_redo_save_reload_and_retry() {
    let root = synvelis_test_support::test_tmp_dir().join("native-batch-commit");
    fs::create_dir_all(&root).unwrap();
    let stage = root.join("stage");
    let bundle = root.join("bundle");
    let media = bundle.join("media");
    fs::create_dir_all(&media).unwrap();
    let (mut c, lanes) = controller();
    let before = c.live().clone();
    let revision = c.live_revision();
    let (session, areas, expected) = record_independent_pair(&mut c, lanes, &stage);
    assert_eq!(*c.live(), before);
    assert_reserved_ids_cannot_be_reused(&before, &stage, session, &media);
    let unavailable = root.join("unavailable");
    fs::write(&unavailable, b"not a directory").unwrap();
    assert!(adopt_native_batch(&mut c, &stage, session, &unavailable).is_err());
    assert_eq!(c.live_revision(), revision);
    assert_eq!(*c.live(), before);
    assert_independent_root_and_selection_refusal(&mut c, &stage, session, &media);
    let commit = adopt_native_batch(&mut c, &stage, session, &media).unwrap();
    assert!(!commit.already_applied);
    assert_eq!(commit.revision.0, revision.0 + 1);
    assert_eq!(c.live().sources.len(), 2);
    assert!(c.live().clips.is_empty());
    assert!(c.live().recording.takes.is_empty());
    assert!(c.live().recording.segments.is_empty());
    let record = commit.recording;
    assert_ne!(record.streams[0].source_id, record.streams[1].source_id);
    for (stream, pcm) in record.streams.iter().zip(&expected) {
        assert_eq!(stream.observation.status, NativeRecordingStatus::Complete);
        verify_source(&media, &stream.observation, pcm);
        let id = stream.source_id.unwrap();
        assert_eq!(
            c.live().sources[&id].content_digest,
            stream.observation.canonical_sha256.as_deref().unwrap()
        );
    }
    assert_eq!(
        record.streams[0].observation.input_speaker_mask,
        Some(ChannelLayout::Mono.speaker_mask().bits())
    );
    assert_eq!(
        record.streams[1].observation.input_speaker_mask,
        Some(ChannelLayout::Stereo.speaker_mask().bits())
    );
    assert_eq!(record.streams[0].observation.first_input_frame, Some(17));
    assert_eq!(record.streams[1].observation.first_input_frame, Some(31));
    assert_ne!(
        record.streams[0].observation.domain,
        record.streams[1].observation.domain
    );
    assert_legacy_native_boundary(&before, c.live());
    assert_native_observation_digest(c.live(), &record);
    assert_duplicate_session_rejected(c.live(), &record);
    assert_reload_rejects_native_cross_domain_collision(c.live(), &record);
    assert_native_merge_requires_typed_application(&before, &c, &media);
    assert!(c.undo().unwrap());
    assert_eq!(*c.live(), before);
    assert!(c.redo().unwrap());
    assert_eq!(c.live().recording.native_recordings[&session], record);
    let mut store = DirectoryBundleStore::create(&bundle).unwrap();
    c.save(&mut store).unwrap();
    let mut reopened = ProjectController::new(
        Project::new(ProjectId::new(0), "reopen"),
        Box::new(CounterIdGenerator::new(1)),
    );
    reopened.load(&store).unwrap();
    assert_eq!(
        reopened.live().recording.native_recordings[&session],
        record
    );
    let finalized = areas[0].finalized_path(0);
    fs::rename(&finalized, finalized.with_extension("held")).unwrap();
    let before_retry = reopened.live_revision();
    let retry = adopt_native_batch(&mut reopened, &stage, session, &media).unwrap();
    assert!(retry.already_applied);
    assert_eq!(retry.revision, before_retry);
    assert_eq!(retry.recording, record);
    assert_eq!(reopened.live().sources.len(), 2);
    for (stream, pcm) in retry.recording.streams.iter().zip(&expected) {
        verify_source(&media, &stream.observation, pcm);
    }
    for (area, bytes) in areas.iter().zip(&expected) {
        assert_eq!(
            fs::read(area.media_path(area.manifest.streams[0].stream_index)).unwrap(),
            *bytes
        );
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn partial_native_stream_stays_unplaced_without_blocking_other_source() {
    let root = synvelis_test_support::test_tmp_dir().join("native-batch-partial");
    fs::create_dir_all(&root).unwrap();
    let stage = root.join("stage");
    let media = root.join("media");
    fs::create_dir_all(&media).unwrap();
    let (mut c, lanes) = controller();
    let a = format(44_100, 1);
    let b = format(48_000, 1);
    let ca = clock(44_100, 12, 10_000, 120);
    let cb = clock(48_000, 13, 20_000, -120);
    let mut backend = ScriptedBackend::new(Arc::clone(&ca));
    let (da, fa) = device(
        &mut backend,
        Arc::clone(&ca),
        a,
        55,
        vec![
            StreamFault::FramePosition {
                at_callback: 2,
                position: 1_000,
            },
            StreamFault::Error {
                at_callback: 2,
                error: DeviceError::ClockDiscontinuity,
            },
        ],
    );
    let (db, fb) = device(&mut backend, Arc::clone(&cb), b, 56, vec![]);
    let mut batch = NativeCaptureBatch::open(
        &mut c,
        &stage,
        &[
            selection(&da, lanes[0], a, 2_000),
            selection(&db, lanes[1], b, 600),
        ],
    )
    .unwrap();
    let session = batch.manifest().session_id;
    assert!(batch.start().unwrap().iter().all(Result::is_ok));
    let (mut ta, mut tb) = (VirtualClockDriver::new(ca), VirtualClockDriver::new(cb));
    for _ in 0..4 {
        let r = da.pump_input_next().unwrap();
        ta.advance_frames(u64::from(r.frames));
        batch.pump();
        let r = db.pump_input_next().unwrap();
        tb.advance_frames(u64::from(r.frames));
        batch.pump();
    }
    assert!(batch.stop().unwrap().iter().all(Result::is_ok));
    let areas = NativeBatchManifest::load(&stage, session)
        .unwrap()
        .areas(&stage)
        .unwrap();
    let partial = inspect_native(&areas[0]).unwrap();
    assert_ne!(partial.fault_bits.unwrap() & FAULT_EPOCH_DISCONTINUITY, 0);
    let original = expected_pcm(&fa, 0, 400, 1);
    assert_eq!(fs::read(areas[0].media_path(0)).unwrap(), original);
    let record = adopt_native_batch(&mut c, &stage, session, &media)
        .unwrap()
        .recording;
    let bad = &record.streams[0];
    assert_eq!(
        bad.observation.status,
        NativeRecordingStatus::RecoverablePrefix
    );
    assert!(bad.source_id.is_none());
    assert_eq!(bad.observation.frames, 400);
    assert_eq!(
        bad.observation.raw_sha256,
        format!("sha256:{:x}", Sha256::digest(&original))
    );
    assert_eq!(fs::read(areas[0].media_path(0)).unwrap(), original);
    let good = &record.streams[1];
    assert!(good.source_id.is_some());
    verify_source(&media, &good.observation, &expected_pcm(&fb, 0, 600, 1));
    assert_eq!(c.live().sources.len(), 1);
    assert!(c.live().clips.is_empty());
    assert!(c.live().recording.takes.is_empty());
    fs::remove_dir_all(root).unwrap();
}

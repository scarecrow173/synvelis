//! Product adoption of measured Native sources. Both input streams use real
//! RF scripted callbacks; virtual observation pairs are actual equal-time
//! ticks from those deterministic clocks, not physical measurements.
use super::*;
use ruviform_media_core::{
    ClockDomainId, ClockEpochId as BackendEpoch, ClockGap, ClockGapKind, ClockSyncRequest,
    RelationFloor, SyncDegradationPolicy, SyncResourceBudget,
};
use synvelis_player::{
    native_clock_sync::{
        MeasuredClockPair, NativeClockSource, OfflineClockError, OfflineClockRequest,
        StreamDirection, StreamRef, derive_native_stages,
    },
    native_derivation::{
        NativeDerivationError, NativeDerivationPrepare, commit_native_derivation,
        prepare_native_derivation,
    },
    resolver::open_verified,
};
use synvelis_project::{ClipExtent, MediaDuration, MediaTimeValue, SourceFrame, TimeAnchor};

struct Pair {
    session: RecordingSessionId,
    areas: Vec<StagingArea>,
    streams: [NativeClockSource; 2],
    pairs: Vec<MeasuredClockPair>,
    originals: [Vec<u8>; 2],
}

fn capture_pair(c: &mut ProjectController, lanes: [LaneId; 2], stage: &Path) -> Pair {
    let a = format(44_100, 1);
    let b = format(48_000, 2);
    // Exact simultaneous oracle: 147 native A frames = 160 native B frames.
    // Distinct nonzero frame origins and backend epochs are deliberate.
    let ca = clock(44_100, 301, 100, 0);
    let cb = clock(48_000, 402, 200, 0);
    let mut backend = ScriptedBackend::new(Arc::clone(&ca));
    let (da, fa) = device(
        &mut backend,
        Arc::clone(&ca),
        a,
        71,
        vec![StreamFault::FramePosition {
            at_callback: 0,
            position: 100,
        }],
    );
    let (db, fb) = device(
        &mut backend,
        Arc::clone(&cb),
        b,
        81,
        vec![StreamFault::FramePosition {
            at_callback: 0,
            position: 200,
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
    let (mut ta, mut tb) = (
        VirtualClockDriver::new(Arc::clone(&ca)),
        VirtualClockDriver::new(Arc::clone(&cb)),
    );
    for _ in 0..4 {
        let report = da.pump_input_next().unwrap();
        ta.advance_frames(u64::from(report.frames));
        batch.pump();
        let report = db.pump_input_next().unwrap();
        tb.advance_frames(u64::from(report.frames));
        batch.pump();
    }
    assert!(batch.stop().unwrap().iter().all(Result::is_ok));
    let manifest = NativeBatchManifest::load(stage, session).unwrap();
    let areas = manifest.areas(stage).unwrap();
    let streams = std::array::from_fn(|i| {
        let actual = inspect_native(&areas[i]).unwrap();
        NativeClockSource {
            stream_id: manifest.streams[i].stream_id,
            capture_epoch: actual.clock.epoch,
            reported: StreamRef {
                device: None,
                direction: StreamDirection::Input,
                format: [a, b][i],
                domain: ClockDomainId::new(actual.clock.domain),
                epoch: Some(BackendEpoch::new([ca.epoch(), cb.epoch()][i])),
            },
            frames: actual.first_input_frame.unwrap()..actual.end_input_frame.unwrap(),
        }
    });
    let pairs = (0..=3)
        .map(|i| {
            let a_frames = i * 147;
            let b_frames = i * 160;
            assert_eq!(
                ca.config().monotonic_nanos_at(a_frames),
                cb.config().monotonic_nanos_at(b_frames)
            );
            MeasuredClockPair {
                source_epoch: streams[0].capture_epoch,
                target_epoch: streams[1].capture_epoch,
                source_backend_epoch: BackendEpoch::new(ca.epoch()),
                target_backend_epoch: BackendEpoch::new(cb.epoch()),
                source_frame: ca.config().tick_at(a_frames),
                target_frame: cb.config().tick_at(b_frames),
            }
        })
        .collect();
    let originals = [
        expected_pcm(&fa, 100, 501, 1),
        expected_pcm(&fb, 200, 701, 2),
    ];
    Pair {
        session,
        areas,
        streams,
        pairs,
        originals,
    }
}

fn conversion<'a>(pair: &'a Pair, raw_sha: &'a str) -> OfflineClockRequest<'a> {
    OfflineClockRequest {
        source: &pair.streams[0],
        target: &pair.streams[1],
        interval: 100..541,
        pairs: &pair.pairs,
        measurement_epoch: pair.streams[0].reported.epoch.unwrap(),
        gap: None,
        latency_frames: Some(7),
        consent: true,
        sync: ClockSyncRequest {
            required_relation: RelationFloor::EstimatedWithin {
                max_error_frames: 2,
            },
            budget: SyncResourceBudget {
                max_drift_ppm: 200,
                max_latency_frames: 100,
                max_buffer_frames: 1024,
                max_error_frames: 2,
            },
            on_degrade: SyncDegradationPolicy::FailStop,
        },
        fit_error_frames: 2,
        max_placement_error_frames: 2,
        max_source_frames: 1024,
        max_output_frames: 1024,
        chunk_frames: 73,
        expected_raw_sha256: raw_sha,
    }
}

fn verify_playable(
    project: &Project,
    source: synvelis_project::SourceId,
    media: &Path,
    expected: &[u8],
    digest: &str,
) {
    let (mut reader, fmt, _, actual_digest) = open_verified(project, source, media).unwrap();
    assert_eq!(actual_digest, digest);
    assert_eq!(fmt.sample_rate.get(), 48_000);
    assert_eq!(fmt.layout.channels(), 1);
    assert_eq!(
        fmt.layout.speaker_mask(),
        ChannelLayout::Mono.speaker_mask()
    );
    let mut pcm = [0.0; 512];
    let out = reader.read_planar(&mut [&mut pcm], 512).unwrap();
    assert_eq!(out.frames, expected.len() / 4);
    assert!(out.eof);
    let actual: Vec<_> = pcm[..out.frames]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    assert_eq!(actual, expected);
}

fn persisted_derivation_validation(
    before: &Project,
    after: &Project,
    id: synvelis_project::SourceId,
) {
    use synvelis_project::{InMemoryStore, ProjectRevision, ProjectStore, SnapshotEnvelope};
    let snapshot = |project: &Project, version| {
        let mut store = InMemoryStore::new();
        let envelope = SnapshotEnvelope {
            schema_version: version,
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
    reopened.load(&snapshot(before, 32)).unwrap();
    assert_eq!(reopened.live(), before);
    assert!(matches!(reopened.load(&snapshot(after, 32)),
        Err(synvelis_project::Error::Validation(reason)) if reason.contains("require schema v33")));
    assert_eq!(reopened.live(), before);
    let mut changed = after.clone();
    changed
        .recording
        .native_derivations
        .get_mut(&id)
        .unwrap()
        .derivation
        .project_anchor_frame += 1;
    assert!(
        reopened
            .load(&snapshot(&changed, synvelis_project::SCHEMA_VERSION))
            .is_err()
    );
    assert_eq!(reopened.live(), before);
    let encoded = serde_json::to_string(&after.recording).unwrap();
    let key = serde_json::to_string(&id).unwrap();
    let value = serde_json::to_string(&after.recording.native_derivations[&id]).unwrap();
    let single = format!(r#""native_derivations":{{{key}:{value}}}"#);
    let duplicate = format!(r#""native_derivations":{{{key}:{value},{key}:{value}}}"#);
    assert!(encoded.contains(&single));
    assert!(
        serde_json::from_str::<RecordingRegistry>(&encoded.replace(&single, &duplicate)).is_err()
    );
}

fn verify_derived_publication(
    prepared: &synvelis_player::native_derivation::PreparedNativeDerivation,
    native: &NativeRecording,
    media: &Path,
    expected_pcm: &[u8],
) -> synvelis_project::native_derivation_data::NativeClockDerivation {
    let receipt = prepared.receipt().clone();
    assert_eq!(receipt.source.backend_epoch, 301);
    assert_eq!(receipt.reference.backend_epoch, 402);
    assert_eq!(receipt.pairs.len(), 4);
    assert_eq!(receipt.grid_error_frames, 0);
    assert_eq!(
        receipt.derived_pcm_sha256,
        format!("sha256:{:x}", Sha256::digest(expected_pcm))
    );
    assert_ne!(
        receipt.derived_canonical_sha256,
        native.streams[0]
            .observation
            .canonical_sha256
            .as_ref()
            .unwrap()
            .as_str()
    );
    let blob = fs::read(
        media.join("blobs/sha256").join(
            receipt
                .derived_canonical_sha256
                .strip_prefix("sha256:")
                .unwrap(),
        ),
    )
    .unwrap();
    assert_eq!(
        receipt.derived_canonical_sha256,
        format!("sha256:{:x}", Sha256::digest(&blob))
    );
    let (channels, rate, samples) = wav_chunks(&blob);
    assert_eq!((channels, rate, samples), (1, 48_000, expected_pcm));
    // Independent RIFF fmt oracle: ordinary unmasked WAVEFORMATEX mono
    // decodes as FrontLeft at this SDK pin. The new derivative must carry
    // the actual captured FrontCenter mask in WAVEFORMATEXTENSIBLE.
    let mut at = 12;
    loop {
        let length =
            usize::try_from(u32::from_le_bytes(blob[at + 4..at + 8].try_into().unwrap())).unwrap();
        if &blob[at..at + 4] == b"fmt " {
            let fmt = &blob[at + 8..at + 8 + length];
            assert_eq!(u16::from_le_bytes(fmt[0..2].try_into().unwrap()), 0xfffe);
            assert_eq!(
                u32::from_le_bytes(fmt[20..24].try_into().unwrap()),
                ChannelLayout::Mono.speaker_mask().bits()
            );
            break;
        }
        at += 8 + length + (length % 2);
    }
    receipt
}

fn verify_derivative_branch_and_retired_clip(
    before: &Project,
    controller: &ProjectController,
    media: &Path,
    id: synvelis_project::SourceId,
) {
    use synvelis_project::{
        InMemoryStore,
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
            if detail == "native-derivative-provenance")));
    }
    let original = controller.live();
    let record = &original.recording.native_derivations[&id];
    let mut removed = ProjectController::new(
        original.clone(),
        Box::new(CounterIdGenerator::new(original.id_watermark)),
    );
    removed
        .apply(Command {
            expected_revision: removed.live_revision(),
            op: ProjectOp::RemoveClip {
                clip_id: record.initial_clip_id,
            },
        })
        .unwrap();
    assert!(!removed.live().clips.contains_key(&record.initial_clip_id));
    assert!(
        removed
            .live()
            .contains_issued_raw_id(record.initial_clip_id.raw())
    );
    assert_eq!(removed.live().recording.native_derivations[&id], *record);
    let mut store = InMemoryStore::new();
    removed.save(&mut store).unwrap();
    let mut reopened = ProjectController::new(
        before.clone(),
        Box::new(CounterIdGenerator::new(before.id_watermark)),
    );
    reopened.load(&store).unwrap();
    assert!(
        reopened
            .live()
            .contains_issued_raw_id(record.initial_clip_id.raw())
    );
    assert_eq!(reopened.live().recording.native_derivations[&id], *record);
}

#[test]
#[allow(clippy::too_many_lines)] // Complete actual publication, adoption, one Undo and fresh reload.
fn measured_native_derivative_keeps_raw_sources_uses_exact_receipt_and_commits_once() {
    let root = synvelis_test_support::test_tmp_dir().join("measured-native-derivative");
    fs::create_dir_all(&root).unwrap();
    let stage = root.join("stage");
    let bundle = root.join("bundle");
    let media = bundle.join("media");
    fs::create_dir_all(&media).unwrap();
    let (mut c, lanes) = controller();
    let pair = capture_pair(&mut c, lanes, &stage);
    let native = adopt_native_batch(&mut c, &stage, pair.session, &media)
        .unwrap()
        .recording;
    let before = c.live().clone();
    let before_revision = c.live_revision();
    let raw_sha = native.streams[0].observation.raw_sha256.clone();
    let conversion = conversion(&pair, &raw_sha);
    let request = NativeDerivationPrepare {
        staging_root: &stage,
        source_session: pair.session,
        reference_session: pair.session,
        media_root: &media,
        conversion: &conversion,
        destination_lane: lanes[0],
        project_anchor_frame: 9000,
    };
    let expected = derive_native_stages(&pair.areas[0], &pair.areas[1], &conversion).unwrap();
    let expected_pcm: Vec<_> = expected.pcm[0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    // Independent integer oracle, distinct from fit/calibration/decoder.
    assert_eq!(expected.target_interval, 200..680);
    assert_eq!(expected.input_step, (147, 160));
    assert_eq!(expected_pcm.len(), 480 * 4);
    assert!(expected.pcm[0].iter().any(|v| v.abs() > 0.05));
    // Preparation creates only separately verified media, not a Project edit.
    let prepared = prepare_native_derivation(&c, &request, &|| false).unwrap();
    assert_eq!(*c.live(), before);
    assert_eq!(c.live_revision(), before_revision);
    let receipt = verify_derived_publication(&prepared, &native, &media, &expected_pcm);
    // Same actual publication cannot be adopted into an independently
    // selected different bundle. The retained token remains retryable.
    let other = root.join("different");
    fs::create_dir_all(&other).unwrap();
    assert!(commit_native_derivation(&mut c, &other, &prepared).is_err());
    assert_eq!(*c.live(), before);
    let commit = commit_native_derivation(&mut c, &media, &prepared).unwrap();
    assert!(!commit.already_applied);
    assert_eq!(commit.revision.0, before_revision.0 + 1);
    assert_eq!(commit.recording.derivation, receipt);
    assert_eq!(c.live().sources.len(), 3);
    assert_eq!(c.live().clips.len(), 1);
    assert_eq!(c.live().recording.native_recordings[&pair.session], native);
    assert!(c.live().recording.takes.is_empty());
    let id = commit.recording.source_id;
    assert!(!native.streams.iter().any(|s| s.source_id == Some(id)));
    let clip = &c.live().clips[&commit.recording.initial_clip_id];
    assert_eq!(clip.source_id, id);
    assert_eq!(
        clip.placement.anchor,
        TimeAnchor::Absolute(MediaTimeValue::new(9000, 1, 48_000).unwrap())
    );
    assert_eq!(
        clip.placement.extent,
        ClipExtent::Absolute(MediaDuration::new(480, 1, 48_000).unwrap())
    );
    assert_eq!(clip.playback.source_region.start(), SourceFrame::ZERO);
    assert_eq!(
        clip.playback.source_region.end(),
        SourceFrame::new(480).unwrap()
    );
    verify_playable(
        c.live(),
        id,
        &media,
        &expected_pcm,
        &receipt.derived_canonical_sha256,
    );
    persisted_derivation_validation(&before, c.live(), id);
    verify_derivative_branch_and_retired_clip(&before, &c, &media, id);
    let retry = commit_native_derivation(&mut c, &media, &prepared).unwrap();
    assert!(retry.already_applied);
    assert_eq!(retry.revision, commit.revision);
    assert_eq!(retry.recording, commit.recording);
    assert!(c.undo().unwrap());
    assert_eq!(*c.live(), before);
    assert!(c.redo().unwrap());
    let mut store = DirectoryBundleStore::create(&bundle).unwrap();
    c.save(&mut store).unwrap();
    let mut reopened = ProjectController::new(
        Project::new(ProjectId::new(0), "reopen"),
        Box::new(CounterIdGenerator::new(1)),
    );
    reopened.load(&store).unwrap();
    assert_eq!(
        reopened.live().recording.native_derivations[&id],
        commit.recording
    );
    verify_playable(
        reopened.live(),
        id,
        &media,
        &expected_pcm,
        &receipt.derived_canonical_sha256,
    );
    assert!(
        commit_native_derivation(&mut reopened, &media, &prepared)
            .unwrap()
            .already_applied
    );
    for (i, row) in native.streams.iter().enumerate() {
        verify_source(&media, &row.observation, &pair.originals[i]);
        assert_eq!(
            fs::read(pair.areas[i].media_path(row.observation.stream_index)).unwrap(),
            pair.originals[i]
        );
    }
    drop(prepared);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn measured_native_derivation_refuses_absent_consent_mixed_epoch_gap_and_stale_placement() {
    let root = synvelis_test_support::test_tmp_dir().join("measured-native-refusal");
    fs::create_dir_all(&root).unwrap();
    let stage = root.join("stage");
    let media = root.join("media");
    fs::create_dir_all(&media).unwrap();
    let (mut c, lanes) = controller();
    let pair = capture_pair(&mut c, lanes, &stage);
    let original = adopt_native_batch(&mut c, &stage, pair.session, &media)
        .unwrap()
        .recording;
    let before = c.live().clone();
    let raw = original.streams[0].observation.raw_sha256.clone();
    let mut wrong = pair.pairs.clone();
    wrong[1].target_backend_epoch = BackendEpoch::new(403);
    let attempt = |conv: &OfflineClockRequest<'_>| {
        prepare_native_derivation(
            &c,
            &NativeDerivationPrepare {
                staging_root: &stage,
                source_session: pair.session,
                reference_session: pair.session,
                media_root: &media,
                conversion: conv,
                destination_lane: lanes[0],
                project_anchor_frame: 9000,
            },
            &|| false,
        )
    };
    let count = fs::read_dir(media.join("blobs/sha256")).unwrap().count();
    let mut no = conversion(&pair, &raw);
    no.consent = false;
    assert!(matches!(
        attempt(&no),
        Err(NativeDerivationError::ConsentOrPolicy)
    ));
    let mut mixed = conversion(&pair, &raw);
    mixed.pairs = &wrong;
    assert!(matches!(
        attempt(&mixed),
        Err(NativeDerivationError::Conversion(
            OfflineClockError::Identity
        ))
    ));
    let mut unknown = conversion(&pair, &raw);
    let mut target = pair.streams[1].clone();
    target.reported.epoch = None;
    unknown.target = &target;
    assert!(matches!(
        attempt(&unknown),
        Err(NativeDerivationError::Identity)
    ));
    let mut gap = conversion(&pair, &raw);
    gap.gap = Some(ClockGap {
        at_source_ticks: 247,
        ticks: 1,
        kind: ClockGapKind::EpochReset,
    });
    assert!(matches!(
        attempt(&gap),
        Err(NativeDerivationError::Conversion(OfflineClockError::Gap))
    ));
    let wrong_raw = conversion(
        &pair,
        "sha256:0000000000000000000000000000000000000000000000000000000000000000",
    );
    assert!(matches!(
        attempt(&wrong_raw),
        Err(NativeDerivationError::Identity)
    ));
    assert_eq!(
        fs::read_dir(media.join("blobs/sha256")).unwrap().count(),
        count
    );
    assert_eq!(*c.live(), before);
    let valid = conversion(&pair, &raw);
    let prepared = attempt(&valid).unwrap();
    c.apply(Command {
        expected_revision: c.live_revision(),
        op: ProjectOp::AddTrack {
            name: "independent edit".into(),
        },
    })
    .unwrap();
    let edited = c.live().clone();
    assert!(commit_native_derivation(&mut c, &media, &prepared).is_err());
    assert_eq!(*c.live(), edited);
    assert!(c.live().recording.native_derivations.is_empty());
    for (i, row) in original.streams.iter().enumerate() {
        verify_source(&media, &row.observation, &pair.originals[i]);
    }
    drop(prepared);
    fs::remove_dir_all(root).unwrap();
}

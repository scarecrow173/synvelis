//! #1038: independent native FLAC bytes → verified blob → live reader → audio.
use ruviform_media_reader::PrefetchConfig;
use std::{fs, path::PathBuf};
use synvelis_library::{ImportTarget, PrincipalId, ProviderContext};
use synvelis_player::{
    HeadlessDriver, PumpPolicy, ResolveError, VerifiedImportError,
    lowering::{EngineConfig, lower},
    resolver::{canonical_format, prepare},
    verified_import::{VerifiedImportRequest, import_verified_local},
};
use synvelis_project::{
    ClipExtent, ClipPlacement, ClipPlayback, Command, CounterIdGenerator, ImportId, MediaDuration,
    MediaTimeValue, PlaybackMapping, Project, ProjectController, ProjectId, ProjectOp, SourceFrame,
    SourceRange, SourceState, TimeAnchor,
};

fn sample(i: u32, channel: u8) -> i16 {
    let left = i16::try_from(i64::from(i) - 32768).unwrap();
    if channel == 0 { left } else { !left }
}

// RFC 9639 fixed block, verbatim subframes; generated without any decoder library.
fn flac(total: u64, channels: u8) -> Vec<u8> {
    verbatim(total, channels, 16)
}
fn verbatim(total: u64, channels: u8, bits: u8) -> Vec<u8> {
    let mut bytes = b"fLaC\x80\0\0\x22\x10\0\x10\0\0\0\0\0\0\0".to_vec();
    let packed =
        (48_000u64 << 44) | (u64::from(channels - 1) << 41) | (u64::from(bits - 1) << 36) | total;
    bytes.extend_from_slice(&packed.to_be_bytes());
    // Independently computed MD5 of signed little-endian stereo PCM.
    bytes.extend_from_slice(if channels == 2 && total != 0 && bits == 16 {
        &[
            0x6a, 0x5e, 0x54, 0x34, 0x9b, 0xd7, 0x1b, 0x08, 0x9e, 0x20, 0x07, 0x90, 0x13, 0x59,
            0x04, 0xdb,
        ]
    } else {
        &[0; 16]
    });
    for packet in 0..16u8 {
        let mut frame = vec![
            0xff,
            0xf8,
            0xca,
            ((channels - 1) << 4) | if bits == 16 { 8 } else { 12 },
            packet,
        ];
        let mut crc = 0u8;
        for b in &frame {
            crc ^= *b;
            for _ in 0..8 {
                crc = (crc << 1) ^ if crc & 0x80 != 0 { 7 } else { 0 };
            }
        }
        frame.push(crc);
        for ch in 0..channels {
            frame.push(2);
            let start = u32::from(packet) * 4096;
            for i in start..start + 4096 {
                frame.extend_from_slice(&sample(i, ch).to_be_bytes());
                if bits == 24 {
                    frame.push(0);
                }
            }
        }
        let mut crc = 0u16;
        for b in &frame {
            crc ^= u16::from(*b) << 8;
            for _ in 0..8 {
                crc = (crc << 1) ^ if crc & 0x8000 != 0 { 0x8005 } else { 0 };
            }
        }
        bytes.extend_from_slice(&frame);
        bytes.extend_from_slice(&crc.to_be_bytes());
    }
    bytes
}

struct Temp(PathBuf);

impl Temp {
    fn setup(name: &str, data: &[u8]) -> (Self, ProjectController, VerifiedImportRequest) {
        let root = synvelis_test_support::test_tmp_dir()
            .join(format!("syn-flac-{}-{name}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let path = root.join("source.bin");
        fs::write(&path, data).unwrap();
        let c = ProjectController::new(
            Project::new(ProjectId::new(1038), "flac"),
            Box::new(CounterIdGenerator::new(1)),
        );
        let req = VerifiedImportRequest {
            path,
            staging_root: root.join("stage"),
            media_root: root.join("media"),
            target: None,
            import_id: Some(ImportId::new(1038)),
        };
        (Temp(root), c, req)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn cx() -> ProviderContext {
    ProviderContext::new(PrincipalId::new("flac").unwrap())
}

fn target(c: &mut ProjectController) -> ImportTarget {
    c.apply(Command {
        expected_revision: c.live_revision(),
        op: ProjectOp::AddTrack {
            name: "track".into(),
        },
    })
    .unwrap();
    let track_id = *c.live().tracks.keys().next().unwrap();
    c.apply(Command {
        expected_revision: c.live_revision(),
        op: ProjectOp::AddLane { track_id },
    })
    .unwrap();
    let lane_id = *c.live().lanes.keys().next().unwrap();
    ImportTarget {
        track_id,
        lane_id,
        placement: ClipPlacement {
            anchor: TimeAnchor::Absolute(MediaTimeValue::new(0, 1, 48000).unwrap()),
            extent: ClipExtent::Absolute(MediaDuration::new(65536, 1, 48000).unwrap()),
        },
        playback: ClipPlayback {
            source_region: SourceRange::try_new(
                SourceFrame::new(0).unwrap(),
                SourceFrame::new(65536).unwrap(),
            )
            .unwrap(),
            mapping: PlaybackMapping::Natural,
        },
    }
}

fn verify_pcm(pcm: &[Vec<f32>], start: u32, n: usize) {
    assert_eq!(pcm.len(), 2);
    for (ch, samples) in pcm.iter().enumerate() {
        assert_eq!(samples.len(), n);
        for (i, v) in samples.iter().enumerate() {
            let index = start + u32::try_from(i).unwrap();
            let expected = f32::from(sample(index, u8::try_from(ch).unwrap())) / 32768.;
            assert_eq!(v.to_bits(), expected.to_bits(), "frame {index} ch {ch}");
        }
    }
}

fn roundtrip(total: u64) {
    let data = flac(total, 2);
    let (_tmp, mut c, mut r) = Temp::setup(&format!("stereo-{total}"), &data);
    r.target = Some(target(&mut c));
    let out = import_verified_local(&mut c, &r, &cx()).unwrap();
    let m = out.media;
    assert_eq!((m.frames, m.channels, m.sample_rate), (65536, 2, 48000));
    assert_eq!(m.declared_frames, (total != 0).then_some(total));
    assert_eq!(m.codec, "flac");
    assert!(m.container.eq_ignore_ascii_case("flac"), "{}", m.container);
    assert_eq!(m.digest, out.import.content_digest.to_string());
    let id = out.import.commit.source_id;
    assert_eq!(c.live().sources[&id].state, SourceState::Verified);
    let rev = c.live_revision();
    assert!(
        import_verified_local(&mut c, &r, &cx())
            .unwrap()
            .verified_revision
            .is_none()
    );
    assert_eq!(c.live_revision(), rev);
    assert_eq!(fs::read(&r.path).unwrap(), data);
    fs::remove_file(&r.path).unwrap();
    let eng = EngineConfig {
        sample_rate: 48000,
        channels: 2,
        block_frames: 256,
    };
    let config = PrefetchConfig {
        sample_rate: 48000,
        channels: 2,
        block_frames: 256,
        block_count: 8,
    };
    let project = c.live();
    let lowered = lower(
        project,
        &|source| Some(canonical_format(project, source, &r.media_root).unwrap()),
        &eng,
    );
    let clip = prepare(project, id, &r.media_root, &config).unwrap();
    let mut driver = HeadlessDriver::new(eng);
    driver.activate(&lowered, vec![clip]).unwrap();
    let report = driver.run(256, PumpPolicy::Every(1)).unwrap();
    verify_pcm(&report.pcm, 0, 65536);
    for offset in [4095u32, 4096, 4097] {
        driver.seek(u64::from(offset)).unwrap();
        let report = driver.run(1, PumpPolicy::Every(1)).unwrap();
        verify_pcm(&report.pcm, offset, 256);
    }
}

#[test]
fn declared_total_and_pcm_checksum() {
    roundtrip(65536);
}
#[test]
fn streaming_total_uses_measured_frames() {
    roundtrip(0);
}

#[test]
fn mono_allowed() {
    let (_tmp, mut c, r) = Temp::setup("mono", &flac(65536, 1));
    let out = import_verified_local(&mut c, &r, &cx()).unwrap();
    assert_eq!((out.media.frames, out.media.channels), (65536, 1));
    assert_eq!(
        canonical_format(c.live(), out.import.commit.source_id, &r.media_root)
            .unwrap()
            .layout
            .channels(),
        1
    );
}

#[test]
fn mismatched_total_bad_crc_bad_md5_truncation_and_other_precision_remain_imported() {
    let mut crc = flac(0, 2);
    crc[110] ^= 1;
    let mut md5 = flac(65536, 2);
    md5[26] ^= 1;
    let mut tail = flac(0, 2);
    tail.pop();
    let other = verbatim(65536, 2, 24);
    for (name, data) in [
        ("over", flac(65537, 2)),
        ("under", flac(65535, 2)),
        ("crc", crc),
        ("md5", md5),
        ("tail", tail),
        ("other", other),
    ] {
        let (_tmp, mut c, r) = Temp::setup(name, &data);
        let err = import_verified_local(&mut c, &r, &cx()).unwrap_err();
        if name == "other" {
            assert!(
                matches!(err, VerifiedImportError::UnsupportedCodec { .. }),
                "{name}: {err}"
            );
        } else {
            assert!(
                matches!(err, VerifiedImportError::Corrupt { .. }),
                "{name}: {err}"
            );
        }
        assert_eq!(c.live().sources.len(), 1);
        let (&id, source) = c.live().sources.iter().next().unwrap();
        assert_eq!(source.state, SourceState::Imported);
        assert!(matches!(
            canonical_format(c.live(), id, &r.media_root),
            Err(ResolveError::UnverifiedSource { .. })
        ));
        let rev = c.live_revision();
        assert!(import_verified_local(&mut c, &r, &cx()).is_err());
        assert_eq!(rev, c.live_revision());
        assert_eq!(fs::read(&r.path).unwrap(), data);
    }
}

#[test]
fn cancel_and_pin_budget_never_promote() {
    let (_tmp, mut c, r) = Temp::setup("budget", &flac(65536, 2));
    let cancelled = cx();
    cancelled.cancel.cancel();
    let mut tiny = cx();
    tiny.limits.max_bytes = 7;
    for cx in [cancelled, tiny] {
        assert!(import_verified_local(&mut c, &r, &cx).is_err());
        assert!(c.live().sources.is_empty());
    }
    assert!(
        import_verified_local(&mut c, &r, &cx())
            .unwrap()
            .verified_revision
            .is_some()
    );
    assert_eq!(c.live().sources.len(), 1);
}

#[test]
fn prepared_flac_audio_placement_requires_real_decode_and_loaded_owner() {
    use synvelis_library::{
        AssetProvider, ImportIntent, ImportStore, LocalBlobDir, LocalFolderProvider, OpaqueLocator,
        RemoteAssetRef, StagedBlobPublisher,
    };
    use synvelis_player::{VERIFIED_IMPORT_PROVIDER, prepare_audio_clip_import};

    for total in [0, 65_536, 65_535] {
        let data = flac(total, 2);
        let (_tmp, mut controller, request) = Temp::setup(&format!("prepared-{total}"), &data);
        let target = target(&mut controller);
        let provider =
            LocalFolderProvider::new(VERIFIED_IMPORT_PROVIDER, request.path.parent().unwrap())
                .unwrap();
        let context = cx();
        let pin = provider
            .pin(
                &RemoteAssetRef {
                    provider: VERIFIED_IMPORT_PROVIDER,
                    locator: OpaqueLocator::new("source.bin").unwrap(),
                },
                &context,
            )
            .unwrap();
        let revision = controller.live_revision();
        let intent = ImportIntent {
            import_id: request.import_id.unwrap(),
            expected_project_revision: revision,
            source: pin,
            target: Some(target),
        };
        let store = ImportStore::new(&request.staging_root, &request.media_root);
        let blobs = LocalBlobDir::new(store.blob_dir());
        let baseline = controller.baseline_identity();
        let result = prepare_audio_clip_import(
            &provider,
            &intent,
            &store,
            &blobs,
            &StagedBlobPublisher,
            &mut controller,
            baseline.clone(),
            &context,
        );
        assert_eq!(controller.live_revision(), revision);
        assert!(controller.live().assets.is_empty());
        assert!(controller.live().sources.is_empty());
        assert!(controller.live().clips.is_empty());
        if total == 65_535 {
            assert!(
                result.is_err(),
                "mismatched declared FLAC length must not prepare"
            );
            continue;
        }
        let receipt = result.unwrap();
        let media = receipt.media();
        assert_eq!(
            (media.frames, media.channels, media.sample_rate),
            (65_536, 2, 48_000)
        );
        assert_eq!(media.declared_frames, (total != 0).then_some(total));
        let mut foreign = ProjectController::new_at_revision(
            controller.live().clone(),
            revision,
            Box::new(CounterIdGenerator::new(100)),
        );
        assert!(receipt.commit(&store, &mut foreign, &context).is_err());
        assert_eq!(foreign.live_revision(), revision);
        assert!(foreign.live().assets.is_empty());
        // The durable byte stage can be retried, but the opaque decoder
        // witness must be created again for the real current owner.
        let receipt = prepare_audio_clip_import(
            &provider,
            &intent,
            &store,
            &blobs,
            &StagedBlobPublisher,
            &mut controller,
            baseline,
            &context,
        )
        .unwrap();
        let outcome = receipt.commit(&store, &mut controller, &context).unwrap();
        assert_eq!(controller.live_revision().0, revision.0 + 1);
        assert_eq!(outcome.source_state, SourceState::Verified);
        assert_eq!(
            controller.live().sources[&outcome.commit.source_id].state,
            SourceState::Verified
        );
        assert_eq!(controller.live().clips.len(), 1);
        assert_eq!(fs::read(&request.path).unwrap(), data);
    }
}

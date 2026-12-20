//! Explicit offline SRC (#1034) through the public import, proxy, resolver and player.
use ruviform_media_reader::PrefetchConfig;
use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
};
use synvelis_player::BlobWriteLease;
use synvelis_player::{
    HeadlessDriver, PumpPolicy,
    fixture::wav_pcm16,
    import::{ImportRequest, import_local},
    lowering::{EngineConfig, lower},
    open_blob_verified,
    proxy::{ProxyError, RateConversionIntent, convert_rate},
    resolver::{canonical_format, prepare},
};
use synvelis_project::{
    ClipExtent, ClipId, ClipPlacement, ClipPlayback, Command, CounterIdGenerator, MediaDuration,
    MediaTimeValue, PlaybackMapping, Project, ProjectController, ProjectId, ProjectOp, SourceFrame,
    SourceId, SourceRange, TimeAnchor,
};

struct Tmp(PathBuf);
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn apply(c: &mut ProjectController, op: ProjectOp) {
    c.apply(Command {
        expected_revision: c.live_revision(),
        op,
    })
    .unwrap();
}

fn setup(
    name: &str,
    rate: u32,
    count: usize,
    target: u32,
) -> (Tmp, ProjectController, SourceId, ClipId) {
    let root = synvelis_test_support::test_tmp_dir()
        .join(format!("syn-src-{}-{name}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let path = root.join("native.wav");
    let mut data = wav_pcm16(2, rate, count);
    for (i, frame) in data[44..].as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let x: i16 = if i < count / 4 {
            8192
        } else if i == count / 2 {
            24576
        } else if i > 3 * count / 4 {
            if i % 2 == 0 { 16384 } else { -16384 }
        } else {
            0
        };
        frame[..2].copy_from_slice(&x.to_le_bytes());
        frame[2..].copy_from_slice(&(-x).to_le_bytes());
    }
    fs::write(&path, &data).unwrap();
    let mut c = ProjectController::new(
        Project::new(ProjectId::new(1034), "src"),
        Box::new(CounterIdGenerator::new(1)),
    );
    let source_id = import_local(
        &mut c,
        &ImportRequest {
            path,
            media_root: root.clone(),
            staging_root: root.join("stage"),
            resume: None,
        },
    )
    .unwrap()
    .commit
    .source_id;
    apply(&mut c, ProjectOp::AddTrack { name: "t".into() });
    let track_id = *c.live().tracks.keys().next().unwrap();
    apply(&mut c, ProjectOp::AddLane { track_id });
    let lane_id = *c.live().lanes.keys().next().unwrap();
    apply(
        &mut c,
        ProjectOp::AddClip {
            lane_id,
            source_id,
            placement: ClipPlacement {
                anchor: TimeAnchor::Absolute(MediaTimeValue::new(-10, 1, target).unwrap()),
                extent: ClipExtent::Absolute(MediaDuration::new(1024, 1, target).unwrap()),
            },
            playback: ClipPlayback {
                mapping: PlaybackMapping::Natural,
                source_region: SourceRange::try_new(
                    SourceFrame::new(127).unwrap(),
                    SourceFrame::new(i64::try_from(count).unwrap()).unwrap(),
                )
                .unwrap(),
            },
        },
    );
    let clip_id = *c.live().clips.keys().next().unwrap();
    (Tmp(root), c, source_id, clip_id)
}

fn play(p: &Project, root: &Path, rate: u32, source_start: u64) {
    let eng = EngineConfig {
        sample_rate: rate,
        channels: 2,
        block_frames: 256,
    };
    let lowered = lower(p, &|id| canonical_format(p, id, root).ok(), &eng);
    assert_eq!(lowered.playbacks.len(), 1);
    let binding = &lowered.playbacks[0];
    assert_eq!(binding.window.engine_start, 0);
    assert_eq!(binding.window.engine_len, 1014);
    assert_eq!(binding.window.source_start, source_start);
    let mut driver = HeadlessDriver::new(eng);
    let config = PrefetchConfig {
        sample_rate: rate,
        channels: 2,
        block_frames: 256,
        block_count: 8,
    };
    let clip = prepare(p, binding.source_id, root, &config).unwrap();
    driver.activate(&lowered, vec![clip]).unwrap();
    let report = driver.run(4, PumpPolicy::Every(1)).unwrap();
    for i in 0..1014 {
        assert!((report.pcm[0][i] - 0.25).abs() < 1e-5);
        assert!((report.pcm[1][i] + 0.25).abs() < 1e-5);
    }
    assert!(report.pcm[0][1014..].iter().all(|v| *v == 0.));
}

fn sweep(name: &str, rate: u32, target: u32, count: usize, remainder: u64) {
    let (tmp, c, id, clip) = setup(name, rate, count, target);
    let old = c.live().clone();
    let intent = RateConversionIntent::capture(&c, id, &tmp.0, target).unwrap();
    let original = fs::read(tmp.0.join("native.wav")).unwrap();
    let eng = EngineConfig {
        sample_rate: target,
        channels: 2,
        block_frames: 256,
    };
    assert!(
        lower(
            c.live(),
            &|s| canonical_format(c.live(), s, &tmp.0).ok(),
            &eng
        )
        .playbacks
        .is_empty()
    );
    let mut digest = None;
    for block in [1, 127, 4096, count] {
        let receipt = convert_rate(
            &c,
            &intent,
            &tmp.0,
            BlobWriteLease::acquire(&tmp.0).unwrap(),
            block,
            &|| false,
        )
        .unwrap()
        .unwrap();
        let blob = receipt.blob();
        assert_eq!(receipt.input_frames, count as u64);
        assert_eq!(receipt.remainder, remainder);
        assert!(receipt.lookahead_frames > 0 && receipt.flush_frames > 0);
        assert_eq!(receipt.trimmed_frames, usize::from(remainder != 0));
        assert_eq!(
            (blob.frames, blob.rate, blob.channels),
            (u64::from(target), target, 2)
        );
        if let Some(previous) = digest {
            assert_eq!(blob.digest, previous);
            assert!(blob.reused);
        } else {
            assert!(!blob.reused);
            let path = open_blob_verified(&tmp.0, &blob.digest).unwrap().path;
            let bytes = fs::read(path).unwrap();
            // Independent F32 WAV inspection. DC and opposite phase,
            // zero-aligned impulse and suppression above destination Nyquist.
            assert_eq!(bytes.len(), 44 + target as usize * 8);
            let mut peak = (0usize, 0f32);
            for (i, frame) in bytes[44..].as_chunks::<8>().0.iter().enumerate() {
                let l = f32::from_le_bytes(frame[..4].try_into().unwrap());
                let r = f32::from_le_bytes(frame[4..].try_into().unwrap());
                assert!((l + r).abs() < 1e-6);
                if i == 1000 {
                    assert!((l - 0.25).abs() < 1e-5);
                }
                if i.abs_diff(target as usize / 2) < 100 && l.abs() > peak.1 {
                    peak = (i, l.abs());
                }
                if rate > target && i > target as usize * 4 / 5 && i + 100 < target as usize {
                    assert!(l.abs() < 0.002, "unfiltered {l}");
                }
            }
            assert_eq!(peak.0, target as usize / 2);
            assert!(peak.1 > 0.60);
            let project = receipt.adopt(&c, clip, &tmp.0).unwrap();
            play(
                &project,
                &tmp.0,
                target,
                127 * u64::from(target) / u64::from(rate) + 10,
            );
        }
        digest = Some(blob.digest.clone());
    }
    assert_eq!(c.live(), &old);
    assert_eq!(fs::read(tmp.0.join("native.wav")).unwrap(), original);
}

#[test]
fn downsample_half_open_windows() {
    sweep("down", 48000, 44100, 48001, 44100);
}
#[test]
fn upsample_exact_second() {
    sweep("up", 44100, 48000, 44100, 0);
}

#[test]
fn identity_rejection_interruption_and_stale_adoption() {
    let (tmp, mut c, id, clip) = setup("cancel", 48000, 48001, 44100);
    let old = c.live().clone();
    let native = RateConversionIntent::capture(&c, id, &tmp.0, 48000).unwrap();
    assert!(
        convert_rate(
            &c,
            &native,
            &tmp.0,
            BlobWriteLease::acquire(&tmp.0).unwrap(),
            127,
            &|| false,
        )
        .unwrap()
        .is_none()
    );
    assert!(RateConversionIntent::capture(&c, id, &tmp.0, 0).is_err());
    let intent = RateConversionIntent::capture(&c, id, &tmp.0, 44100).unwrap();
    let mut bad = intent.clone();
    bad.algorithm_id = "not-supported".into();
    assert!(
        convert_rate(
            &c,
            &bad,
            &tmp.0,
            BlobWriteLease::acquire(&tmp.0).unwrap(),
            127,
            &|| false,
        )
        .is_err()
    );
    let calls = Cell::new(0);
    assert!(matches!(
        convert_rate(
            &c,
            &intent,
            &tmp.0,
            BlobWriteLease::acquire(&tmp.0).unwrap(),
            127,
            &|| {
                calls.set(calls.get() + 1);
                calls.get() > 50
            }
        ),
        Err(ProxyError::Cancelled)
    ));
    assert!(!tmp.0.join("blobs/sha256").exists());
    let receipt = convert_rate(
        &c,
        &intent,
        &tmp.0,
        BlobWriteLease::acquire(&tmp.0).unwrap(),
        4096,
        &|| false,
    )
    .unwrap()
    .unwrap();
    assert_eq!(c.live(), &old);
    apply(&mut c, ProjectOp::AddTrack { name: "new".into() });
    assert!(receipt.adopt(&c, clip, &tmp.0).is_err());
    assert_eq!(c.live().sources.len(), 1);
}

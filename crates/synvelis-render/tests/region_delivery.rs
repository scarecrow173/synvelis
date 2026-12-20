//! #1062: real adjacent WAVs, manifest-last publication and verified restart.
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf};
use synvelis_player::{
    fixture::wav_pcm16,
    import::{ImportRequest, import_local},
};
use synvelis_project::{
    ClipExtent, ClipPlacement, ClipPlayback, Command, CounterIdGenerator, MediaDuration,
    MediaTimeValue, PlaybackMapping, Project, ProjectController, ProjectId, ProjectOp, SourceFrame,
    SourceRange, TimeAnchor,
    cue::{CueAnchor, CueExtent, CueOrigin, CueV1},
};
use synvelis_render::{
    ExportJob, FrameInterval, RenderSnapshot,
    delivery::DeliveryRecipe,
    region::{RegionBatchV1, RegionFailure, RegionItem, RegionRecipe},
};
struct Session {
    dir: PathBuf,
    snapshot: RenderSnapshot,
    items: Vec<RegionItem>,
}
impl Session {
    fn new(tag: &str) -> Self {
        let dir = synvelis_test_support::test_tmp_dir()
            .join(format!("regions-{tag}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        fs::create_dir(dir.join("out")).unwrap();
        let path = dir.join("input.wav");
        let mut wav = wav_pcm16(2, 48000, 960);
        for (s, bytes) in (-480i16..480).zip(wav[44..].as_chunks_mut::<4>().0) {
            bytes[..2].copy_from_slice(&s.to_le_bytes());
            bytes[2..].copy_from_slice(&(-s).to_le_bytes());
        }
        fs::write(&path, wav).unwrap();
        let mut c = ProjectController::new(
            Project::new(ProjectId::new(1), "regions"),
            Box::new(CounterIdGenerator::new(1)),
        );
        let source_id = import_local(
            &mut c,
            &ImportRequest {
                path,
                media_root: dir.join("media"),
                staging_root: dir.join("stage"),
                resume: None,
            },
        )
        .unwrap()
        .commit
        .source_id;
        let op = |c: &mut ProjectController, op| {
            c.apply(Command {
                expected_revision: c.live_revision(),
                op,
            })
            .unwrap()
        };
        op(
            &mut c,
            ProjectOp::AddTrack {
                name: "source".into(),
            },
        );
        let track_id = *c.live().tracks.keys().next().unwrap();
        op(&mut c, ProjectOp::AddLane { track_id });
        op(&mut c, ProjectOp::AddTrackStrip { track_id });
        let lane_id = *c.live().lanes.keys().next().unwrap();
        op(
            &mut c,
            ProjectOp::AddClip {
                lane_id,
                source_id,
                placement: ClipPlacement {
                    anchor: TimeAnchor::Absolute(MediaTimeValue::new(0, 1, 48000).unwrap()),
                    extent: ClipExtent::Absolute(MediaDuration::new(960, 1, 48000).unwrap()),
                },
                playback: ClipPlayback {
                    mapping: PlaybackMapping::Natural,
                    source_region: SourceRange::try_new(
                        SourceFrame::new(0).unwrap(),
                        SourceFrame::new(960).unwrap(),
                    )
                    .unwrap(),
                },
            },
        );
        let at = |frame| CueAnchor::Absolute { frame, rate: 48000 };
        let region = |start| CueV1 {
            label: "same / label".into(),
            anchor: at(start),
            extent: CueExtent::Range(at(start + 480)),
            origin: CueOrigin::Manual,
        };
        c.insert_cues(c.live_revision(), &[region(0), region(480)])
            .unwrap();
        let items = c
            .live()
            .cues
            .keys()
            .zip([0, 480])
            .map(|(&cue_id, start)| RegionItem {
                cue_id,
                variant_id: 1,
                range: FrameInterval::new(start, start + 480).unwrap(),
                loop_range: if start == 0 {
                    None
                } else {
                    Some(FrameInterval::new(600, 840).unwrap())
                },
            })
            .collect();
        let snapshot = RenderSnapshot::freeze(&c, dir.join("media"));
        Self {
            dir,
            snapshot,
            items,
        }
    }
    fn out(&self) -> PathBuf {
        self.dir.join("out")
    }
    fn plan(&self) -> RegionBatchV1 {
        RegionBatchV1::prepare(&self.snapshot, recipe(), self.items.clone()).unwrap()
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}
fn recipe() -> RegionRecipe {
    RegionRecipe {
        rate: 48000,
        channels: 2,
        tail_frames: 0,
        delivery: DeliveryRecipe::default(),
    }
}

#[test]
fn adjacent_files_preserve_exact_samples_and_publish_manifest_last() {
    let mut s = Session::new("neighbors");
    s.items.reverse();
    let plan = s.plan();
    let manifest = s.out().join("regions-v1.json");
    let r = plan.run(&s.snapshot, &s.out(), None, &ExportJob::new(), |_| {
        assert!(!manifest.exists());
    });
    assert_eq!(r.failure(), None);
    assert_eq!(r.files().len(), 2);
    assert_ne!(r.files()[0].name, r.files()[1].name);
    assert_eq!(
        r.files()[1].loop_body,
        Some(FrameInterval::new(120, 360).unwrap())
    );
    let mut joined = Vec::new();
    for file in r.files() {
        assert_eq!(file.emitted, 480);
        let bytes = fs::read(s.out().join(&file.name)).unwrap();
        assert_eq!(bytes.len(), 1964);
        assert_eq!(
            file.pcm_sha256.as_slice(),
            &Sha256::digest(&bytes[44..])[..]
        );
        assert_eq!(file.file_sha256.as_slice(), &Sha256::digest(&bytes)[..]);
        joined.extend_from_slice(&bytes[44..]);
    }
    assert_eq!(joined, fs::read(s.dir.join("input.wav")).unwrap()[44..]);
    let old = fs::read(&manifest).unwrap();
    let v: serde_json::Value = serde_json::from_slice(&old).unwrap();
    assert_eq!(v["version"], 1);
    assert_eq!(v["files"][1]["loop_body"]["start"], 120);
    assert_eq!(
        plan.run(&s.snapshot, &s.out(), None, &ExportJob::new(), |_| {})
            .failure(),
        Some(RegionFailure::Occupied)
    );
    assert_eq!(fs::read(&manifest).unwrap(), old);
}

#[test]
fn invalid_windows_missing_sources_and_mutation_fail_before_staging() {
    let mut s = Session::new("bad");
    let mut duplicate = s.items.clone();
    duplicate.push(duplicate[0]);
    assert!(RegionBatchV1::prepare(&s.snapshot, recipe(), duplicate).is_err());
    let mut bad = s.items.clone();
    bad[1].range.end = 480;
    assert!(RegionBatchV1::prepare(&s.snapshot, recipe(), bad).is_err());
    let mut over = s.items.clone();
    over[1].loop_range = Some(FrameInterval::new(600, 961).unwrap());
    assert!(RegionBatchV1::prepare(&s.snapshot, recipe(), over).is_err());
    let plan = s.plan();
    s.snapshot.project.name.push('!');
    assert_eq!(
        plan.run(&s.snapshot, &s.out(), None, &ExportJob::new(), |_| {})
            .failure(),
        Some(RegionFailure::Mismatch)
    );
    s.snapshot.project.name.pop();
    s.snapshot.media_root = s.dir.join("missing");
    assert_eq!(
        plan.run(&s.snapshot, &s.out(), None, &ExportJob::new(), |_| {})
            .failure(),
        Some(RegionFailure::Invalid)
    );
    assert_eq!(fs::read_dir(s.out()).unwrap().count(), 0);
}

#[test]
fn interruption_preserves_first_file_and_checks_pins_and_hashes_before_resume() {
    let s = Session::new("partial");
    let plan = s.plan();
    let job = ExportJob::new();
    let partial = plan.run(&s.snapshot, &s.out(), None, &job, |_| job.cancel.cancel());
    assert_eq!(partial.failure(), Some(RegionFailure::Cancelled));
    assert_eq!(partial.files().len(), 1);
    let manifest = s.out().join("regions-v1.json");
    assert!(!manifest.exists());
    let first = s.out().join(&partial.files()[0].name);
    let old = fs::read(&first).unwrap();
    let mut alt = recipe();
    alt.tail_frames = 2;
    let other = RegionBatchV1::prepare(&s.snapshot, alt, s.items.clone()).unwrap();
    let restart = |b: &RegionBatchV1| {
        b.run(
            &s.snapshot,
            &s.out(),
            Some(&partial),
            &ExportJob::new(),
            |_| {},
        )
    };
    assert_eq!(restart(&other).failure(), Some(RegionFailure::Mismatch));
    fs::write(&first, b"changed").unwrap();
    assert_eq!(restart(&plan).failure(), Some(RegionFailure::Mismatch));
    assert!(!manifest.exists());
    fs::write(&first, &old).unwrap();
    let completed = plan.run(
        &s.snapshot,
        &s.out(),
        Some(&partial),
        &ExportJob::new(),
        |f| assert_eq!(f.range.start, 480),
    );
    assert_eq!(completed.failure(), None);
    assert!(manifest.exists());
    assert_eq!(fs::read(&first).unwrap(), old);
}

#[test]
fn second_file_publication_failure_never_reports_complete() {
    let s = Session::new("second");
    let plan = s.plan();
    let second = s
        .out()
        .join(format!("{}-{:016x}.wav", s.items[1].cue_id, 1));
    let r = plan.run(&s.snapshot, &s.out(), None, &ExportJob::new(), |_| {
        fs::write(&second, b"not ours").unwrap();
    });
    assert_eq!(r.failure(), Some(RegionFailure::Render));
    assert_eq!(r.files().len(), 1);
    assert_eq!(fs::read(second).unwrap(), b"not ours");
    assert!(!s.out().join("regions-v1.json").exists());
}

//! Public playback path for the explicit, revision-bound fixed-ratio proxy.
use ruviform_media_reader::PrefetchConfig;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use synvelis_player::{
    EngineConfig, HeadlessDriver, PumpPolicy,
    fixture::wav_pcm16,
    import::{ImportRequest, import_local},
    lowering::lower,
    open_blob_verified,
    proxy::{ProxyError, StretchIntent, render_stretch},
    resolver::prepare,
};
use synvelis_project::{
    ClipExtent, ClipId, ClipPlacement, ClipPlayback, Command, CounterIdGenerator, MediaDuration,
    MediaTimeValue, PlaybackMapping, Project, ProjectController, ProjectId, ProjectOp, SourceFrame,
    SourceRange, StretchRatio, TimeAnchor,
};

fn apply(c: &mut ProjectController, op: ProjectOp) {
    c.apply(Command {
        expected_revision: c.live_revision(),
        op,
    })
    .unwrap();
}

fn fixture(ratio: (u32, u32), frames: i64, impulse: i16) -> (ProjectController, ClipId, PathBuf) {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "sv-stretch-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).unwrap();
    let path = root.join("source.wav");
    let mut bytes = wav_pcm16(2, 48_000, 48_032);
    bytes[44..].fill(0);
    // Actual selected source starts at 19. An independent large impulse
    // before the window must never appear in the proxy.
    bytes[44..46].copy_from_slice(&i16::MAX.to_le_bytes());
    let peak = 44 + (19 + 63) * 4;
    bytes[peak..peak + 2].copy_from_slice(&impulse.to_le_bytes());
    bytes[peak + 2..peak + 4].copy_from_slice(&(-impulse).to_le_bytes());
    fs::write(&path, bytes).unwrap();
    let mut c = ProjectController::new(
        Project::new(ProjectId::new(17), "stretch"),
        Box::new(CounterIdGenerator::new(1)),
    );
    let media_root = root.join("media");
    let source_id = import_local(
        &mut c,
        &ImportRequest {
            path,
            staging_root: root.join("staging"),
            media_root: media_root.clone(),
            resume: None,
        },
    )
    .unwrap()
    .commit
    .source_id;
    apply(
        &mut c,
        ProjectOp::AddTrack {
            name: "track".into(),
        },
    );
    let track_id = *c.live().tracks.keys().next().unwrap();
    apply(&mut c, ProjectOp::AddLane { track_id });
    let lane_id = *c.live().lanes.keys().next().unwrap();
    apply(
        &mut c,
        ProjectOp::AddClip {
            lane_id,
            source_id,
            placement: ClipPlacement {
                anchor: TimeAnchor::Absolute(MediaTimeValue::new(0, 1, 48_000).unwrap()),
                extent: ClipExtent::Absolute(MediaDuration::new(frames, 1, 48_000).unwrap()),
            },
            playback: ClipPlayback {
                source_region: SourceRange::try_new(
                    SourceFrame::new(19).unwrap(),
                    SourceFrame::new(48_019).unwrap(),
                )
                .unwrap(),
                mapping: PlaybackMapping::SimpleStretch(
                    StretchRatio::new(ratio.0, ratio.1).unwrap(),
                ),
            },
        },
    );
    let clip = *c.live().clips.keys().next().unwrap();
    (c, clip, media_root)
}

#[test]
fn ratio_direction_and_linked_impulse_survive_partitioning_reuse_and_seek() {
    for (ratio, frames, impulse) in [
        ((2, 1), 24_000, 8192_i16),
        ((1, 2), 96_000, 8192),
        ((2, 1), 24_000, 0),
    ] {
        let (c, clip, root) = fixture(ratio, frames, impulse);
        let original = c.live().clone();
        let intent = StretchIntent::capture(&c, clip, &root).unwrap();
        let first = render_stretch(&c, &intent, &root, 127, &|| false).unwrap();
        let next = render_stretch(&c, &intent, &root, 48_000, &|| false).unwrap();
        assert_eq!(first.key(), next.key());
        assert_eq!(first.key().source_frames, 48_000);
        assert_eq!(first.blob().frames, u64::try_from(frames).unwrap());
        assert_eq!(first.blob().channels, 2);
        assert_eq!(first.blob().digest, next.blob().digest);
        assert!(next.blob().reused);
        let projection = next.adopt(&c, &root).unwrap();
        let id = projection.clips[&clip].source_id;
        assert_ne!(id, original.clips[&clip].source_id);
        let prepared = prepare(
            &projection,
            id,
            &root,
            &PrefetchConfig {
                block_frames: 128,
                block_count: 4,
                channels: 2,
                sample_rate: 48_000,
            },
        )
        .unwrap();
        let config = EngineConfig {
            sample_rate: 48_000,
            channels: 2,
            block_frames: 128,
        };
        let graph = lower(&projection, &|_| Some(prepared.canonical), &config);
        assert_eq!(graph.playbacks.len(), 1);
        let mut player = HeadlessDriver::new(config);
        player.activate(&graph, vec![prepared]).unwrap();
        let pcm = player.run(1, PumpPolicy::Every(1)).unwrap().pcm;
        assert_eq!(pcm[0][63], f32::from(impulse) / 32768.0);
        for (l, r) in pcm[0].iter().zip(&pcm[1]) {
            assert_eq!(*l, -*r);
        }
        assert!(pcm[0][..63].iter().all(|v| *v == 0.0));
        player.seek(63).unwrap();
        assert_eq!(
            player.run(1, PumpPolicy::Every(1)).unwrap().pcm[0][0],
            pcm[0][63]
        );
        assert_eq!(*c.live(), original);
        assert_eq!(c.live_revision(), intent.revision);
    }
}

#[test]
fn stale_cancelled_tampered_or_fractionally_inconsistent_results_never_rebind() {
    let (mut c, clip, root) = fixture((2, 1), 24_000, 1024);
    let original = c.live().clone();
    let mut intent = StretchIntent::capture(&c, clip, &root).unwrap();
    assert!(matches!(
        render_stretch(&c, &intent, &root, 128, &|| true),
        Err(ProxyError::Cancelled)
    ));
    let receipt = render_stretch(&c, &intent, &root, 128, &|| false).unwrap();
    intent.key.algorithm_id = "unavailable";
    assert!(render_stretch(&c, &intent, &root, 128, &|| false).is_err());
    let path = open_blob_verified(&root, &receipt.blob().digest)
        .unwrap()
        .path;
    let intact = fs::read(&path).unwrap();
    fs::write(&path, b"broken proxy").unwrap();
    assert!(receipt.adopt(&c, &root).is_err());
    fs::write(&path, intact).unwrap();
    assert!(receipt.adopt(&c, &root).is_ok());
    assert!(c.undo().unwrap());
    assert!(!c.live().clips.contains_key(&clip));
    assert!(receipt.adopt(&c, &root).is_err());
    assert!(c.redo().unwrap());
    assert_eq!(*c.live(), original);
    assert!(receipt.adopt(&c, &root).is_err());
    let (odd, clip, root) = fixture((1, 2), 95_999, 0);
    assert!(StretchIntent::capture(&odd, clip, &root).is_err());
}

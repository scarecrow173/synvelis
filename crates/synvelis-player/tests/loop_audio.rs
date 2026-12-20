//! Public L1 route: real local import, verified decode and graph output.
use ruviform_media_reader::PrefetchConfig;
use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};
use synvelis_player::{
    EngineConfig, HeadlessDriver, PumpPolicy,
    driver::ActivateError,
    fixture::{fixture_sample_f32, write_fixture},
    import::{ImportRequest, import_local},
    lowering::lower,
    resolver::prepare,
};
use synvelis_project::{
    ClipExtent, ClipPlacement, ClipPlayback, Command, CounterIdGenerator, MediaDuration,
    MediaTimeValue, PlaybackMapping, Project, ProjectController, ProjectId, ProjectOp, SourceFrame,
    SourceRange, TimeAnchor,
};

fn apply(c: &mut ProjectController, op: ProjectOp) {
    c.apply(Command {
        expected_revision: c.live_revision(),
        op,
    })
    .unwrap();
}

fn active(
    anchor: i64,
    extent: i64,
    end: i64,
    block: usize,
) -> Result<HeadlessDriver, ActivateError> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let root = synvelis_test_support::test_tmp_dir().join(format!(
        "sv-loop-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).unwrap();
    let path = root.join("source.wav");
    write_fixture(&path, 2, 48_000, 64).unwrap();
    let mut c = ProjectController::new(
        Project::new(ProjectId::new(7), "loop"),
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
                anchor: TimeAnchor::Absolute(MediaTimeValue::new(anchor, 1, 48_000).unwrap()),
                extent: ClipExtent::Absolute(MediaDuration::new(extent, 1, 48_000).unwrap()),
            },
            playback: ClipPlayback {
                source_region: SourceRange::try_new(
                    SourceFrame::new(10).unwrap(),
                    SourceFrame::new(end).unwrap(),
                )
                .unwrap(),
                mapping: PlaybackMapping::Loop,
            },
        },
    );
    let config = EngineConfig {
        sample_rate: 48_000,
        channels: 2,
        block_frames: block,
    };
    let mut ready = prepare(
        c.live(),
        source_id,
        &media_root,
        &PrefetchConfig {
            block_frames: 2,
            block_count: 3,
            channels: 2,
            sample_rate: 48_000,
        },
    )
    .unwrap();
    if end == 64 {
        // An already-queued same-position seek must never impersonate
        // the exact boundary requested by loop preparation.
        ready
            .handle
            .seek(ruviform_media_reader::SourceFrame(10))
            .unwrap();
        ready.producer.pump().unwrap();
        ready.producer.pump().unwrap();
        ready
            .handle
            .seek(ruviform_media_reader::SourceFrame(31))
            .unwrap();
        ready.producer.pump().unwrap();
    }
    let mut missing = c.live().clone();
    missing.sources.remove(&source_id);
    let rejected = lower(&missing, &|_| Some(ready.canonical), &config);
    assert_eq!(rejected.playbacks.len(), 0);
    assert!(matches!(
        rejected.skipped.as_slice(),
        [synvelis_player::SkippedPlayback::MissingSource { .. }]
    ));
    let graph = lower(c.live(), &|_| Some(ready.canonical), &config);
    assert_eq!(graph.playbacks.len(), 1, "{:?}", graph.skipped);
    let mut driver = HeadlessDriver::new(config);
    let result = driver.activate(&graph, vec![ready]);
    let _ = fs::remove_dir_all(&root);
    result.map(|_| driver)
}

#[test]
fn product_loop_is_half_open_and_seek_is_partition_independent() {
    for block in [1_usize, 2, 7, 64] {
        let mut player = active(0, 8, 13, block).unwrap();
        let output = player
            .run(10_usize.div_ceil(block), PumpPolicy::Every(0))
            .unwrap();
        for (ch, plane) in output.pcm.iter().enumerate() {
            let samples = [10, 11, 12, 10, 11, 12, 10, 11].map(|f| fixture_sample_f32(ch, f));
            assert_eq!(plane[..8], samples);
            assert!(plane[8..].iter().all(|v| *v == 0.0));
        }
        player.seek(5).unwrap();
        let output = player
            .run(4_usize.div_ceil(block), PumpPolicy::Every(1))
            .unwrap();
        for (ch, plane) in output.pcm.iter().enumerate() {
            assert_eq!(plane[..3], [12, 10, 11].map(|f| fixture_sample_f32(ch, f)));
            assert!(plane[3..].iter().all(|v| *v == 0.0));
        }
    }
}

#[test]
fn negative_anchor_and_single_frame_period_do_not_shift_or_expand() {
    let mut player = active(-2, 8, 13, 7).unwrap();
    let out = player.run(1, PumpPolicy::Every(1)).unwrap();
    assert_eq!(
        out.pcm[0][..6],
        [12, 10, 11, 12, 10, 11].map(|f| fixture_sample_f32(0, f))
    );
    assert_eq!(out.pcm[0][6], 0.0);
    let mut player = active(2, 1_000_000_000, 11, 64).unwrap();
    let out = player.run(1, PumpPolicy::Every(0)).unwrap();
    assert_eq!(out.pcm[0][..2], [0.0; 2]);
    assert_eq!(out.pcm[0][2..], [fixture_sample_f32(0, 10); 62]);
}

#[test]
fn rejects_period_past_verified_media_even_when_clip_is_short() {
    assert!(matches!(
        active(0, 1, 65, 8),
        Err(ActivateError::InvalidLoop(_))
    ));
}

#[test]
fn period_larger_than_prefetch_capacity_round_trips() {
    let mut player = active(0, 56, 64, 64).unwrap();
    let out = player.run(1, PumpPolicy::Every(0)).unwrap();
    for (i, sample) in out.pcm[0][..56].iter().enumerate() {
        assert_eq!(*sample, fixture_sample_f32(0, 10 + i % 54));
    }
}

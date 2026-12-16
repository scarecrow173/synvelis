//! #1041 label boundaries, pre-roll and explicit ownership.
use ruviform_media_core::FrameRate;
use synvelis_project::{
    Asset, AssetId, ClipExtent, ClipId, ClipPlacement, ClipPlayback, Command, CounterIdGenerator,
    InMemoryStore, MediaDuration, MediaTimeValue, PlaybackMapping, Project, ProjectController,
    ProjectId, ProjectOp, ProjectRevision, Source, SourceFrame, SourceId, SourceRange, SourceState,
    TimeAnchor,
    spot::{SpotIntent, SpotQuantize},
};

fn df(tc: &str) -> SpotIntent<'_> {
    SpotIntent {
        revision: ProjectRevision(0),
        clip: ClipId::new(5),
        source: SourceId::new(2),
        tc,
        rate: FrameRate::new(30_000, 1001).unwrap(),
        drop: true,
        day_delta: 0,
        origin_tc: "00:00:00;00",
        nudge_frames: 0,
        engine_rate: 48_000,
        quantize: SpotQuantize::Exact,
    }
}
#[test]
fn dropped_labels_cycle_and_five_frames_are_exact() {
    for bad in [
        "00:01:00;00",
        "00:01:00;01",
        "00:00:00:00",
        "24:00:00;00",
        "00:00:00;30",
    ] {
        assert!(df(bad).position().is_err());
    }
    let five = df("00:00:00;05").position().unwrap();
    assert_eq!(
        (five.sample, five.remainder, five.frames_per_day),
        (8008, 0, 2_589_408)
    );
    let minute = df("00:01:00;02").position().unwrap();
    assert_eq!(minute.sample, 1800 * 8008 / 5);
    assert_eq!(
        (
            minute.label.minutes(),
            minute.label.seconds(),
            minute.label.frames()
        ),
        (1, 0, 2)
    );
    let ten = SpotIntent {
        quantize: SpotQuantize::Floor,
        ..df("00:10:00;00")
    }
    .position()
    .unwrap();
    assert_eq!((ten.sample, ten.remainder), (17_982 * 8008 / 5, 6000));
    let nudged = SpotIntent {
        nudge_frames: 1,
        ..df("00:00:59;29")
    }
    .position()
    .unwrap();
    assert_eq!(nudged, minute);
}

#[test]
fn exact_vs_floor_and_explicit_midnight_offsets() {
    let mut s = SpotIntent {
        origin_tc: "00:00:00;01",
        ..df("00:00:00;00")
    };
    assert!(s.position().is_err());
    s.quantize = SpotQuantize::Floor;
    let p = s.position().unwrap();
    assert_eq!(
        (p.sample, p.remainder, p.denominator),
        (-1602, 12000, 30000)
    );
    s.origin_tc = "23:59:59;29";
    assert!(s.position().unwrap().sample < -4_000_000_000);
    s.day_delta = 1;
    assert_eq!(s.position().unwrap().sample, 1601);
    s.nudge_frames = -1;
    let at = s.position().unwrap();
    assert_eq!(
        (at.sample, at.day_delta, at.label.hours(), at.label.frames()),
        (0, 0, 23, 29)
    );
    s.day_delta = i64::MAX;
    assert!(s.position().is_err());
    s.day_delta = i64::MIN;
    assert!(s.position().is_err());
    s.day_delta = 0;
    s.drop = false;
    assert!(s.position().is_err());
    for fps in [24, 25, 30, 50] {
        let ndf = SpotIntent {
            rate: FrameRate::from_fps(fps).unwrap(),
            drop: false,
            tc: "00:00:01:00",
            origin_tc: "00:00:00:00",
            ..df("")
        };
        if fps == 50 {
            assert!(ndf.position().is_err());
        } else {
            assert_eq!(ndf.position().unwrap().sample, 48000);
        }
    }
}

fn session() -> ProjectController {
    let mut p = Project::new(ProjectId::new(42), "edit");
    let asset_id = AssetId::new(1);
    let source_id = SourceId::new(2);
    p.assets.insert(
        asset_id,
        Asset {
            id: asset_id,
            digest: "aa".into(),
        },
    );
    p.sources.insert(
        source_id,
        Source {
            id: source_id,
            asset_id,
            content_digest: "aa".into(),
            state: SourceState::Verified,
        },
    );
    let mut c = ProjectController::new(p, Box::new(CounterIdGenerator::new(3)));
    let op = |c: &mut ProjectController, op| {
        c.apply(Command {
            expected_revision: c.live_revision(),
            op,
        })
        .unwrap()
    };
    op(&mut c, ProjectOp::AddTrack { name: "hit".into() });
    let track_id = *c.live().tracks.keys().next().unwrap();
    op(&mut c, ProjectOp::AddLane { track_id });
    let lane_id = *c.live().lanes.keys().next().unwrap();
    op(
        &mut c,
        ProjectOp::AddClip {
            lane_id,
            source_id,
            placement: ClipPlacement {
                anchor: TimeAnchor::Absolute(MediaTimeValue::new(0, 1, 48000).unwrap()),
                extent: ClipExtent::Absolute(MediaDuration::new(12, 1, 48000).unwrap()),
            },
            playback: ClipPlayback {
                mapping: PlaybackMapping::Natural,
                source_region: SourceRange::try_new(
                    SourceFrame::new(0).unwrap(),
                    SourceFrame::new(12).unwrap(),
                )
                .unwrap(),
            },
        },
    );
    c
}

#[test]
fn preview_is_read_only_and_one_confirmation_is_an_absolute_undoable_move() {
    let mut c = session();
    let before = c.live().clone();
    let id = *before.clips.keys().next().unwrap();
    let s = SpotIntent {
        clip: id,
        revision: c.live_revision(),
        ..df("00:00:00;05")
    };
    let review = s.preview(&c).unwrap();
    assert_eq!(review.position().sample, 8008);
    assert_eq!(c.live(), &before);
    assert_eq!(c.live_revision(), s.revision);
    review.accept(&mut c).unwrap();
    assert!(review.accept(&mut c).is_err());
    let anchor = TimeAnchor::Absolute(MediaTimeValue::new(8008, 1, 48000).unwrap());
    assert_eq!(c.live().clips[&id].placement.anchor, anchor);
    assert!(c.undo().unwrap());
    assert_eq!(c.live().clips, before.clips);
    let fresh = SpotIntent {
        revision: c.live_revision(),
        ..s
    };
    fresh.preview(&c).unwrap().accept(&mut c).unwrap();
    c.apply(Command {
        expected_revision: c.live_revision(),
        op: ProjectOp::AddTempoEvent {
            tick: 10,
            bpm_milli: 60_000,
        },
    })
    .unwrap();
    let mut store = InMemoryStore::new();
    c.save(&mut store).unwrap();
    c.load(&store).unwrap();
    assert_eq!(c.live().clips[&id].placement.anchor, anchor);
    assert_eq!(c.live().clips[&id].playback, before.clips[&id].playback);
    assert_eq!(c.live().tempo_map.ppqn, before.tempo_map.ppqn);
}

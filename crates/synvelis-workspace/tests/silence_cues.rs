//! #1063 source-origin proposals through the public verified WAV pipeline.
use std::{cell::Cell, fs, path::PathBuf};
use synvelis_player::{
    fixture::wav_pcm16,
    import::{ImportRequest, import_local},
};
use synvelis_project::{
    ClipExtent, ClipId, ClipPlacement, ClipPlayback, Command, CounterIdGenerator, MediaDuration,
    MediaTimeValue, PlaybackMapping, Project, ProjectController, ProjectId, ProjectOp, SourceFrame,
    SourceRange, TimeAnchor,
};
use synvelis_workspace::silence::{SilenceError, SilenceSettings, propose_silence};
struct Session {
    dir: PathBuf,
    c: ProjectController,
    id: ClipId,
}
impl Session {
    fn new(tag: &str, trim: i64) -> Self {
        let dir = synvelis_test_support::test_tmp_dir()
            .join(format!("silence-{tag}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("input.wav");
        let mut wav = wav_pcm16(2, 48000, 12);
        wav[44..].fill(0);
        wav[44..46].copy_from_slice(&32767_i16.to_le_bytes());
        wav[46..48].copy_from_slice(&32767_i16.to_le_bytes());
        wav[64..66].copy_from_slice(&4096_i16.to_le_bytes()); // exactly 0.125 in L only
        fs::write(&path, wav).unwrap();
        let mut c = ProjectController::new(
            Project::new(ProjectId::new(1), "voices"),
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
        let lane_id = *c.live().lanes.keys().next().unwrap();
        op(
            &mut c,
            ProjectOp::AddClip {
                lane_id,
                source_id,
                placement: ClipPlacement {
                    anchor: TimeAnchor::Absolute(MediaTimeValue::new(-1, 1, 48000).unwrap()),
                    extent: ClipExtent::Absolute(MediaDuration::new(12 - trim, 1, 48000).unwrap()),
                },
                playback: ClipPlayback {
                    mapping: PlaybackMapping::Natural,
                    source_region: SourceRange::try_new(
                        SourceFrame::new(trim).unwrap(),
                        SourceFrame::new(12).unwrap(),
                    )
                    .unwrap(),
                },
            },
        );
        let id = *c.live().clips.keys().next().unwrap();
        Self { dir, c, id }
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}
fn options(block: usize) -> SilenceSettings {
    SilenceSettings {
        threshold: 0.125,
        minimum: Some(4),
        block,
    }
}

#[test]
fn every_partition_is_strict_all_channels_and_flushes_once() {
    let defaults = SilenceSettings::default();
    assert_eq!(defaults.minimum_at(16000), 4000);
    assert_eq!(defaults.minimum_at(48000), 12000);
    assert_eq!(defaults.minimum_at(44101), 11026);
    let mut s = Session::new("parts", 0);
    let media = s.dir.join("media");
    let rev = s.c.live_revision();
    let original = fs::read(s.dir.join("input.wav")).unwrap();
    for block in 1..=12 {
        let p = propose_silence(&s.c, s.id, &media, options(block), 8, &|| false).unwrap();
        let spans: Vec<_> = p
            .regions()
            .iter()
            .map(|r| {
                (
                    r.source.start().value(),
                    r.source.end().value(),
                    r.start,
                    r.end,
                )
            })
            .collect();
        assert_eq!(spans, [(1, 5, 0, 4), (6, 12, 5, 11)]);
        assert_eq!(p.inputs().2, 4);
        assert_eq!(p.inputs().3, 48000);
    }
    assert_eq!(s.c.live_revision(), rev);
    let p = propose_silence(&s.c, s.id, &media, options(4), 8, &|| false).unwrap();
    assert_eq!(p.accept(&mut s.c, 9, &[0]), Err(SilenceError::Stale));
    assert_eq!(p.accept(&mut s.c, 8, &[0, 0]), Err(SilenceError::Invalid));
    p.accept(&mut s.c, 8, &[0, 1]).unwrap();
    assert_eq!(s.c.live().cues.len(), 2);
    assert_eq!(p.accept(&mut s.c, 8, &[0]), Err(SilenceError::Stale));
    s.c.undo().unwrap();
    assert!(s.c.live().cues.is_empty());
    assert_eq!(fs::read(s.dir.join("input.wav")).unwrap(), original);
}
#[test]
fn trim_intersection_owner_change_missing_media_and_interruption() {
    let mut s = Session::new("trim", 3);
    let media = s.dir.join("media");
    let calls = Cell::new(0);
    let stop = || {
        calls.set(calls.get() + 1);
        calls.get() > 4
    };
    assert_eq!(
        propose_silence(&s.c, s.id, &media, options(1), 1, &stop).unwrap_err(),
        SilenceError::Incomplete
    );
    assert_eq!(
        propose_silence(&s.c, s.id, &s.dir.join("missing"), options(4), 1, &|| false).unwrap_err(),
        SilenceError::Incomplete
    );
    let p = propose_silence(&s.c, s.id, &media, options(3), 1, &|| false).unwrap();
    let r = &p.regions()[0];
    assert_eq!(
        (
            r.source.start().value(),
            r.source.end().value(),
            r.start,
            r.end
        ),
        (3, 5, -1, 1)
    );
    s.c.apply(Command {
        expected_revision: s.c.live_revision(),
        op: ProjectOp::AddTempoEvent {
            tick: 100,
            bpm_milli: 200_000,
        },
    })
    .unwrap();
    assert_eq!(p.accept(&mut s.c, 1, &[1]), Err(SilenceError::Stale));
    assert!(s.c.live().cues.is_empty());
}

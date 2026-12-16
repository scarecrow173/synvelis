//! #1060 lossless conform, authority and state recovery.
use synvelis_project::{
    Asset, AssetId, CounterIdGenerator, InMemoryStore, Project, ProjectController, ProjectId,
    ProjectRevision, ProjectStore, SCHEMA_VERSION, SnapshotEnvelope,
    picture::{
        PictureClock, PictureEditV1, PictureItem, PictureOrigin, PictureRef, PictureReview,
        PtsInterval,
    },
    snapshot::ContentDigest,
};
fn digest() -> ContentDigest {
    ContentDigest::sha256(b"approved-local-video")
}
fn session() -> ProjectController {
    let mut p = Project::new(ProjectId::new(123), "movie");
    let id = AssetId::new(1);
    p.assets.insert(
        id,
        Asset {
            id,
            digest: digest().to_string(),
        },
    );
    ProjectController::new(p, Box::new(CounterIdGenerator::new(2)))
}
fn clock() -> PictureClock {
    PictureClock { num: 1, den: 25 }
}
fn clip(source_in: i64, duration: i64) -> PictureRef {
    PictureRef {
        asset_id: AssetId::new(1),
        asset_digest: digest(),
        stream_id: 2,
        source_time_base: clock(),
        source_in,
        duration,
        source_end: 60,
        vfr: None,
    }
}
fn edition() -> PictureEditV1 {
    PictureEditV1 {
        sequence_clock: clock(),
        origin: PictureOrigin::Tick(0),
        items: vec![
            PictureItem::Clip(clip(10, 25)),
            PictureItem::Gap { duration: 5 },
            PictureItem::Clip(clip(50, 10)),
        ],
    }
}
#[test]
fn frame_exact_cut_gap_cut_one_undo_save_and_reopen() {
    let mut c = session();
    let before = c.live().clone();
    let next = edition();
    let rev = c.live_revision();
    let review = PictureReview::prepare(&c, Some(next.clone())).unwrap();
    assert_eq!(review.editions(), (None, Some(&next)));
    assert_eq!(c.live(), &before);
    assert_eq!(c.live_revision(), rev);
    review.accept(&mut c).unwrap();
    assert!(review.accept(&mut c).is_err());
    assert_eq!(c.live().clips, before.clips);
    let e = c.live().picture.as_ref().unwrap();
    let read = |sample| {
        e.target(sample, 48000)
            .unwrap()
            .map(|s| (s.item, s.interval.start))
    };
    assert_eq!(read(-1), None);
    assert_eq!(read(0), Some((0, 10)));
    assert_eq!(read(47_999), Some((0, 34)));
    assert_eq!(read(48_000), None);
    assert_eq!(read(57_599), None);
    assert_eq!(read(57_600), Some((2, 50)));
    assert_eq!(read(76_799), Some((2, 59)));
    assert_eq!(read(76_800), None);
    assert!(c.undo().unwrap());
    assert!(c.live().picture.is_none());
    assert!(c.redo().unwrap());
    let mut store = InMemoryStore::new();
    c.save(&mut store).unwrap();
    c.load(&store).unwrap();
    assert_eq!(c.live().picture.as_ref(), Some(&next));
    PictureReview::prepare(&c, None)
        .unwrap()
        .accept(&mut c)
        .unwrap();
    assert!(c.live().picture.is_none());
}
#[test]
fn rejects_invalid_clock_trim_vfr_conform_unapproved_asset_and_overflow() {
    let c = session();
    let before = c.live().clone();
    for kind in 0..8 {
        let mut e = edition();
        let PictureItem::Clip(a) = &mut e.items[0] else {
            unreachable!()
        };
        match kind {
            0 => a.source_in = 36,
            1 => a.duration = 0,
            2 => a.asset_digest = ContentDigest::sha256(b"other"),
            3 => a.source_time_base.num = 0,
            4 => a.vfr = Some(vec![PtsInterval { start: 10, end: 20 }]),
            5 => e.origin = PictureOrigin::Tick(i64::MAX),
            6 => e.sequence_clock.den = 0,
            _ => a.source_in = i64::MAX,
        }
        assert!(PictureReview::prepare(&c, Some(e)).is_err());
        assert_eq!(c.live(), &before);
    }
    let mut v = serde_json::to_value(edition()).unwrap();
    v["items"][0]["clip"]["retime"] = serde_json::json!(2);
    assert!(serde_json::from_value::<PictureEditV1>(v).is_err());
}
#[test]
fn a_single_reference_keeps_unequal_pts_and_clears_uncovered_time() {
    let mut c = session();
    let mut r = clip(0, 10);
    r.vfr = Some(vec![
        PtsInterval { start: 0, end: 1 },
        PtsInterval { start: 1, end: 5 },
        PtsInterval { start: 7, end: 10 },
    ]);
    let mut e = edition();
    e.items = vec![PictureItem::Clip(r)];
    PictureReview::prepare(&c, Some(e.clone()))
        .unwrap()
        .accept(&mut c)
        .unwrap();
    let read = |sample| e.target(sample, 25).unwrap().map(|s| s.interval.start);
    assert_eq!(read(0), Some(0));
    assert_eq!(read(1), Some(1));
    assert_eq!(read(4), Some(1));
    assert_eq!(read(5), None);
    assert_eq!(read(6), None);
    assert_eq!(read(7), Some(7));
    assert_eq!(read(10), None);
}
#[test]
fn v18_is_empty_and_cannot_inject_a_picture_lane() {
    let mut c = session();
    let before = c.live().clone();
    for (schema, forged) in [(18, true), (SCHEMA_VERSION, true), (18, false)] {
        let mut p = before.clone();
        p.id_watermark = 2;
        if forged {
            let mut e = edition();
            if schema == SCHEMA_VERSION {
                e.origin = PictureOrigin::Tick(i64::MAX);
            }
            p.picture = Some(e);
        }
        let env = SnapshotEnvelope {
            project_id: p.project_id,
            revision: ProjectRevision(1),
            schema_version: schema,
            project: p,
        };
        let mut store = InMemoryStore::new();
        store
            .save(
                &env.project_id.to_tagged(),
                env.revision,
                &serde_json::to_vec(&env).unwrap(),
            )
            .unwrap();
        if forged {
            assert!(c.load(&store).is_err());
            assert_eq!(c.live(), &before);
        } else {
            c.load(&store).unwrap();
            assert!(c.live().picture.is_none());
        }
    }
}

#[test]
fn an_audio_grid_origin_is_not_rounded_to_the_nearest_video_frame() {
    let mut e = edition();
    let c = PictureClock {
        num: 1001,
        den: 30_000,
    };
    e.sequence_clock = c;
    let mut r = clip(0, 6);
    r.source_time_base = c;
    e.items = vec![PictureItem::Clip(r)];
    assert_eq!(e.target(8007, 48000).unwrap().unwrap().source_tick, 4);
    assert_eq!(e.target(8008, 48000).unwrap().unwrap().source_tick, 5);
    e.origin = PictureOrigin::Sample {
        frame: 4800,
        rate: 48000,
    };
    assert_eq!(e.target(4800, 48000).unwrap().unwrap().source_tick, 0);
    assert_eq!(e.target(12807, 48000).unwrap().unwrap().source_tick, 4);
    assert_eq!(e.target(12808, 48000).unwrap().unwrap().source_tick, 5);
    assert!(e.target(14410, 48000).unwrap().is_none());
    assert_eq!(e.origin.first_sample(c, 5, 48000).unwrap(), 12808);
    assert_eq!(e.origin.first_sample(c, 1, 48000).unwrap(), 6402);
    assert_eq!(e.origin.first_sample(c, -1, 48000).unwrap(), 3199);
}

#[test]
fn picture_only_fork_cannot_claim_clean_merge_when_legacy_apply_would_drop_it() {
    use synvelis_project::{
        diff::{ComparisonDomain, ComparisonDomains, ComparisonIssue},
        merge::{MergeBudget, MergeConflict, MergeInput, MergeOverall, plan_merge},
        snapshot::{BlobProbe, BlobRead, SnapshotCancel, SnapshotResolver},
    };
    struct ApprovedMedia(String);
    impl BlobProbe for ApprovedMedia {
        fn probe(&self, expected: &str) -> BlobRead {
            if expected == self.0 {
                BlobRead::Present(b"approved-local-video".to_vec())
            } else {
                BlobRead::Absent
            }
        }
    }
    let mut c = session();
    let capture = |c: &ProjectController| {
        SnapshotResolver::new()
            .capture_live(
                c,
                c.live_revision(),
                &SnapshotCancel::new(),
                Some(&ApprovedMedia(digest().to_string())),
            )
            .unwrap()
    };
    let base = capture(&c);
    PictureReview::prepare(&c, Some(edition()))
        .unwrap()
        .accept(&mut c)
        .unwrap();
    let changed = capture(&c);
    for (ours, theirs) in [(&changed, &base), (&base, &changed)] {
        let plan = plan_merge(&MergeInput {
            base: &base,
            ours,
            theirs,
            domains: ComparisonDomains([ComparisonDomain::Project].into_iter().collect()),
            budget: MergeBudget::default(),
        })
        .unwrap();
        assert_ne!(plan.overall(), MergeOverall::Clean);
        assert_eq!(plan.conflicts(), [MergeConflict::UnsupportedProjection]);
        assert_eq!(plan.changes(), []);
        assert!(plan.unresolved().iter().any(|row| matches!(
            &row.issue,
            ComparisonIssue::PartialProjection {
                domain: ComparisonDomain::Project,
                detail,
            } if detail == "picture-merge-needs-typed-field-application"
        )));
    }
}

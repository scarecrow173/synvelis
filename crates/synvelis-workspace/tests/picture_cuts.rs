//! #1064: actual RF planar YUV kernels, never a compositor screenshot.
use ruviform_media_core::{MediaTime, TimeBase};
use ruviform_ui::{
    dock::ViewInstanceId,
    view::{AttachEpochAllocator, CellValue, ComponentSpec, ViewHost},
};
use ruviform_video_core::{
    ColorInfo, ColorPrimaries, ColorRange, MatrixCoefficients, PixelFormat,
    TransferCharacteristics, VideoFrame,
};
use synvelis_project::{
    Asset, AssetId, CounterIdGenerator, InMemoryStore, Project, ProjectController, ProjectId,
    Source, SourceId, SourceState,
    cue::CueAnchor,
    picture::{
        PictureClock, PictureEditV1, PictureItem, PictureOrigin, PictureRef, PictureReview,
        PtsInterval,
    },
    snapshot::ContentDigest,
};
use synvelis_workspace::picture_cuts::{CutError, CutReview, CutThreshold};
fn digest() -> ContentDigest {
    ContentDigest::sha256(b"verified planar fixture")
}
fn session(vfr: bool) -> ProjectController {
    session_for(vfr, 5, 8)
}
fn session_for(vfr: bool, start: i64, duration: i64) -> ProjectController {
    session_for_clock(vfr, start, duration, PictureClock { num: 1, den: 25 })
}
fn session_for_clock(
    vfr: bool,
    start: i64,
    duration: i64,
    clock: PictureClock,
) -> ProjectController {
    session_for_asset(vfr, start, duration, clock, digest(), 0)
}

fn session_for_asset(
    vfr: bool,
    start: i64,
    duration: i64,
    clock: PictureClock,
    asset_digest: ContentDigest,
    stream_id: u32,
) -> ProjectController {
    let mut p = Project::new(ProjectId::new(2), "cuts");
    let asset_id = AssetId::new(3);
    p.assets.insert(
        asset_id,
        Asset {
            id: asset_id,
            digest: asset_digest.to_string(),
        },
    );
    let id = SourceId::new(4);
    p.sources.insert(
        id,
        Source {
            id,
            asset_id,
            content_digest: asset_digest.to_string(),
            state: SourceState::Verified,
        },
    );
    let mut c = ProjectController::new(p, Box::new(CounterIdGenerator::new(5)));
    let clip = PictureRef {
        asset_id,
        asset_digest: asset_digest,
        stream_id,
        source_time_base: clock,
        source_in: start,
        duration,
        source_end: start + duration + 17,
        vfr: vfr.then(|| {
            vec![PtsInterval {
                start,
                end: start + 2,
            }]
        }),
    };
    let doc = PictureEditV1 {
        sequence_clock: clock,
        origin: PictureOrigin::Sample {
            frame: 400,
            rate: 48000,
        },
        items: vec![PictureItem::Clip(clip)],
    };
    PictureReview::prepare(&c, Some(doc))
        .unwrap()
        .accept(&mut c)
        .unwrap();
    c
}
const DARK: [u8; 4] = [20, 20, 230, 230];
const LIGHT: [u8; 4] = [230, 230, 20, 20];
fn plane(t: i64, y: [u8; 4], range: ColorRange) -> VideoFrame {
    plane_at(MediaTime::new(t, TimeBase::new(1, 25).unwrap()), y, range)
}
fn plane_at(pts: MediaTime, y: [u8; 4], range: ColorRange) -> VideoFrame {
    let mut f = VideoFrame::new_owned(PixelFormat::Yuv420p, 2, 2, pts).unwrap();
    f.set_color(ColorInfo {
        primaries: ColorPrimaries::Bt709,
        transfer: TransferCharacteristics::Bt709,
        matrix: MatrixCoefficients::Bt709,
        range,
        hdr: None,
    });
    f.plane_mut(0).unwrap().data_mut().copy_from_slice(&y);
    f
}
#[test]
fn same_histogram_opposite_pixels_and_selection_undo() {
    let mut c = session(false);
    let before = c.live().clone();
    let mut review =
        CutReview::begin(&c, SourceId::new(4), 5, 48000, CutThreshold::default()).unwrap();
    let mut push = |i, y| {
        review
            .push(digest(), 5, Some(plane(i, y, ColorRange::Full)))
            .unwrap()
    };
    assert!(push(5, DARK).is_none());
    let score = push(6, LIGHT).unwrap();
    assert_eq!(
        (score.raw_sad, score.clipped_sad, score.denominator),
        (840, 840, 1020)
    );
    assert_eq!(push(7, LIGHT).unwrap().clipped_sad, 0);
    assert!(push(8, DARK).is_some());
    let mut only_uv = plane(9, DARK, ColorRange::Full);
    only_uv.plane_mut(1).unwrap().data_mut().fill(218);
    assert_eq!(
        review
            .push(digest(), 5, Some(only_uv))
            .unwrap()
            .unwrap()
            .clipped_sad,
        0
    );
    assert_eq!(review.proposals().len(), 2);
    assert_eq!(review.proposals()[0].sample, 2320);
    assert_eq!(c.live(), &before);
    assert_eq!(review.accept(&mut c, 6, &[0]), Err(CutError::Stale));
    assert_eq!(review.accept(&mut c, 5, &[1, 1]), Err(CutError::Selection));
    review.accept(&mut c, 5, &[1]).unwrap();
    assert_eq!(c.live().cues.len(), 1);
    assert_eq!(
        c.live().cues.values().next().unwrap().anchor,
        CueAnchor::Absolute {
            frame: 6160,
            rate: 48000
        }
    );
    assert_eq!(review.accept(&mut c, 5, &[0]), Err(CutError::Stale));
    let synvelis_project::cue::CueOrigin::Analysis {
        span, algorithm, ..
    } = &c.live().cues.values().next().unwrap().origin
    else {
        panic!("analysis pin missing");
    };
    assert_eq!((span.start().value(), span.end().value()), (7, 9));
    assert!(algorithm.contains("threshold=3:5"));
    assert!(c.undo().unwrap());
    assert!(c.live().cues.is_empty());
    assert_eq!(c.live().picture, before.picture);
}
#[test]
fn raw_limited_clip_and_invalidated_history() {
    let mut c = session(false);
    let mut r = CutReview::begin(&c, SourceId::new(4), 1, 48000, CutThreshold::default()).unwrap();
    let p = |t, y| Some(plane(t, y, ColorRange::Limited));
    r.push(digest(), 1, p(5, [0; 4])).unwrap();
    let v = r.push(digest(), 1, p(6, [255; 4])).unwrap().unwrap();
    assert_eq!(
        (
            v.raw_sad,
            v.clipped_sad,
            v.denominator,
            v.out_of_range_pairs
        ),
        (1020, 876, 876, 4)
    );
    assert!(r.push(digest(), 1, p(6, DARK)).unwrap().is_none());
    assert!(r.push(digest(), 1, p(8, LIGHT)).unwrap().is_none());
    assert!(r.push(digest(), 1, p(7, DARK)).unwrap().is_none());
    assert_eq!(r.push(digest(), 2, p(8, LIGHT)), Err(CutError::Stale));
    assert!(r.push(digest(), 1, p(9, DARK)).unwrap().is_none());
    assert_eq!(r.push(digest(), 1, None), Err(CutError::Unknown));
    assert_eq!(
        r.push(digest(), 1, Some(plane(10, DARK, ColorRange::Unspecified))),
        Err(CutError::Unknown)
    );
    assert_eq!(r.proposals().len(), 1);
    PictureReview::prepare(&c, None)
        .unwrap()
        .accept(&mut c)
        .unwrap();
    assert_eq!(r.accept(&mut c, 1, &[0]), Err(CutError::Stale));
    assert_eq!(
        CutReview::begin(
            &session(true),
            SourceId::new(4),
            4,
            48000,
            CutThreshold::default()
        )
        .err(),
        Some(CutError::Unknown)
    );
}

#[test]
fn review_table_preserves_integer_pts_and_raw_and_clipped_evidence_without_writing() {
    const START: i64 = 9_007_199_254_740_994;
    let mut c = session_for(false, START, 8);
    let before = c.live().clone();
    let mut review =
        CutReview::begin(&c, SourceId::new(4), 5, 48000, CutThreshold::default()).unwrap();
    for (step, y) in [[0; 4], [255; 4], [0; 4]].into_iter().enumerate() {
        review
            .push(
                digest(),
                5,
                Some(plane(
                    START + i64::try_from(step).unwrap(),
                    y,
                    ColorRange::Limited,
                )),
            )
            .unwrap();
    }

    // Exclude the second hit at the half-open endpoint. Exact PTS must not
    // round through f64 or be mistaken for the project's sample position.
    let page = review.review_page(&c, 5, &(2320..4240), 0).unwrap();
    assert_eq!(page.total(), 1);
    let mut epochs = AttachEpochAllocator::new();
    let mut host = ViewHost::new(ViewInstanceId::new(7).unwrap(), epochs.mint());
    host.mount(page.view_spec()).unwrap();
    let ComponentSpec::Table(table) = &host.spec().unwrap().root else {
        panic!("expected a real Ruviform table");
    };
    assert!(table.selection.is_none());
    let text_cells = table.rows[0]
        .iter()
        .map(|cell| match cell {
            Some(CellValue::Text(value)) => value.as_str(),
            _ => panic!("exact integer evidence must be represented as text"),
        })
        .collect::<Vec<_>>();
    assert_eq!(
        &text_cells[..9],
        &[
            "2320 @ 48000 Hz",
            "9007199254740994 @ 1/25 s",
            "9007199254740995 @ 1/25 s",
            "Limited",
            "1020",
            "876",
            "876/876",
            "4",
            "0,0 2x2",
        ]
    );
    assert_eq!(c.live(), &before);
    review
        .accept_candidates(&mut c, 5, &[page.rows()[0].key])
        .unwrap();
    assert_eq!(c.live().cues.len(), 1);
    assert_eq!(
        c.live().cues.values().next().unwrap().anchor,
        CueAnchor::Absolute {
            frame: 2320,
            rate: 48000,
        }
    );
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &before);
}

#[test]
fn candidates_are_bounded_sorted_and_cannot_be_retargeted_to_another_review() {
    let mut c = session_for(false, 5, 300);
    let before = c.live().clone();
    let begin = |c: &ProjectController| {
        CutReview::begin(c, SourceId::new(4), 6, 48000, CutThreshold::default()).unwrap()
    };
    let mut review = begin(&c);
    let mut fresh = begin(&c);
    let feed = |review: &mut CutReview, pts| {
        let y = if pts % 2 == 0 { DARK } else { LIGHT };
        review.push(digest(), 6, Some(plane(pts, y, ColorRange::Full)))
    };
    // Arrive in order 7,8 then reverse to 5,6; re-observing 7,8
    // must not create a duplicate key, or pin row positions to arrival order.
    for pts in [7, 8, 5, 6, 7, 8].into_iter().chain(9..267) {
        feed(&mut review, pts).unwrap();
        feed(&mut fresh, pts).unwrap();
    }
    let a = review.review_page(&c, 6, &(0..i64::MAX), 0).unwrap();
    let b = review.review_page(&c, 6, &(0..i64::MAX), 256).unwrap();
    assert_eq!(a.total(), 261);
    assert_eq!(a.rows().len(), 256);
    assert_eq!(b.rows().len(), 5);
    assert_eq!(a.rows()[0].evidence.delta.current_pts.value(), 6);
    assert_eq!(a.rows()[255].evidence.delta.current_pts.value(), 261);
    assert_eq!(b.rows()[0].evidence.delta.current_pts.value(), 262);
    let captured = [b.rows()[0].key, a.rows()[0].key];
    assert_eq!(
        fresh.accept_candidates(&mut c, 6, &captured),
        Err(CutError::Stale)
    );
    assert_eq!(
        review.accept_candidates(&mut c, 7, &captured),
        Err(CutError::Stale)
    );
    assert_eq!(
        review.accept_candidates(&mut c, 6, &[captured[0], captured[0]]),
        Err(CutError::Selection)
    );
    assert!(matches!(
        review.review_page(&c, 7, &(0..i64::MAX), 0),
        Err(CutError::Stale)
    ));
    assert_eq!(c.live(), &before);
    review.accept_candidates(&mut c, 6, &captured).unwrap();
    assert_eq!(c.live().cues.len(), 2);
    let mut samples: Vec<_> = c
        .live()
        .cues
        .values()
        .map(|cue| match cue.anchor {
            CueAnchor::Absolute { frame, rate: 48000 } => frame,
            _ => panic!("picture candidates use the reviewed project rate"),
        })
        .collect();
    samples.sort_unstable();
    assert_eq!(samples, [2320, 493_840]);
    assert!(matches!(
        review.review_page(&c, 6, &(0..i64::MAX), 0),
        Err(CutError::Stale)
    ));
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &before);
}

#[test]
fn session_notifies_only_after_the_guarded_cut_selection_commits() {
    use synvelis_workspace::ProjectSession;

    let mut session = ProjectSession::new(session(false));
    let original = session.project().clone();
    let revision = session.revision();
    let mut review = CutReview::begin(
        session.controller(),
        SourceId::new(4),
        8,
        48000,
        CutThreshold::default(),
    )
    .unwrap();
    for (pts, y) in [(5, DARK), (6, LIGHT)] {
        review
            .push(digest(), 8, Some(plane(pts, y, ColorRange::Full)))
            .unwrap();
    }
    let page = review
        .review_page(session.controller(), 8, &(0..10_000), 0)
        .unwrap();
    let key = page.rows()[0].key;

    assert_eq!(
        session.accept_picture_cut_candidates(&review, 9, &[key]),
        Err(CutError::Stale)
    );
    assert_eq!(
        session.accept_picture_cut_candidates(&review, 8, &[]),
        Err(CutError::Selection)
    );
    assert_eq!(session.revision(), revision);
    assert_eq!(session.project(), &original);
    assert_eq!(session.engine().graph_builds(), 0);

    let committed = session
        .accept_picture_cut_candidates(&review, 8, &[key])
        .unwrap();
    assert_eq!(session.engine().graph_builds(), 1);
    assert_eq!(session.engine().last_built_revision(), committed);
    assert_eq!(
        session.project().cues.values().next().unwrap().anchor,
        CueAnchor::Absolute {
            frame: 2320,
            rate: 48000
        }
    );
    assert_eq!(
        session.accept_picture_cut_candidates(&review, 8, &[key]),
        Err(CutError::Stale)
    );
    assert_eq!(session.engine().graph_builds(), 1);
    assert!(session.undo().unwrap());
    assert_eq!(session.project(), &original);
    assert_eq!(session.engine().graph_builds(), 2);
}

#[test]
fn saved_unreduced_cfr_clock_accepts_canonical_frames_but_not_another_grid() {
    use synvelis_project::cue::CueOrigin;
    use synvelis_workspace::ProjectSession;

    let stored_clock = PictureClock {
        num: 2002,
        den: 60_000,
    };
    let mut authored = session_for_clock(false, 5, 8, stored_clock);
    let edition = authored
        .live()
        .picture
        .as_ref()
        .unwrap()
        .identity()
        .unwrap();
    let mut store = InMemoryStore::new();
    authored.save(&mut store).unwrap();
    let mut reopened = ProjectController::new(
        Project::new(ProjectId::new(99), "before reopening"),
        Box::new(CounterIdGenerator::new(1)),
    );
    reopened.load(&store).unwrap();
    let saved_edit = reopened.live().picture.as_ref().unwrap();
    assert_eq!(saved_edit.sequence_clock, stored_clock);
    assert_eq!(saved_edit.identity().unwrap(), edition);
    let [PictureItem::Clip(clip)] = saved_edit.items.as_slice() else {
        panic!("the saved edition must still contain the approved clip");
    };
    assert_eq!(clip.source_time_base, stored_clock);

    let mut session = ProjectSession::new(reopened);
    let before = session.project().clone();
    let epoch = 11;
    let clock = TimeBase::new(1001, 30_000).unwrap();
    let at = |tick| MediaTime::new(tick, clock);
    let start = plane_at(at(5), DARK, ColorRange::Full);
    let mut review = CutReview::begin(
        session.controller(),
        SourceId::new(4),
        epoch,
        48_000,
        CutThreshold::default(),
    )
    .unwrap();

    // A differently spaced grid can represent the same physical instant;
    // it is not eligible evidence of distance between adjacent source ticks.
    let other = MediaTime::new(12, TimeBase::new(1001, 60_000).unwrap());
    assert_eq!(other, at(6));
    assert_eq!(
        review
            .push(
                digest(),
                epoch,
                Some(plane_at(other, LIGHT, ColorRange::Full))
            )
            .unwrap_err(),
        CutError::Unknown
    );
    assert!(review.proposals().is_empty());

    assert!(review.push(digest(), epoch, Some(start)).unwrap().is_none());
    let delta = review
        .push(
            digest(),
            epoch,
            Some(plane_at(at(6), LIGHT, ColorRange::Full)),
        )
        .unwrap()
        .unwrap();
    assert_eq!((delta.anchor_pts, delta.current_pts), (at(5), at(6)));
    assert_eq!(
        (delta.raw_sad, delta.clipped_sad, delta.denominator),
        (840, 840, 1020)
    );
    let page = review
        .review_page(session.controller(), epoch, &(2002..2003), 0)
        .unwrap();
    assert_eq!(page.total(), 1); // 400 + ceil(48,000 × 1001 / 30,000).
    assert_eq!(page.rows()[0].evidence.sample, 2002);
    assert_eq!(page.rows()[0].evidence.edition, edition);
    assert_eq!(session.project(), &before);
    assert_eq!(session.engine().graph_builds(), 0);

    let key = page.rows()[0].key;
    session
        .accept_picture_cut_candidates(&review, epoch, &[key])
        .unwrap();
    let cue = session.project().cues.values().next().unwrap();
    assert_eq!(
        cue.anchor,
        CueAnchor::Absolute {
            frame: 2002,
            rate: 48_000
        }
    );
    let CueOrigin::Analysis {
        span, algorithm, ..
    } = &cue.origin
    else {
        panic!("there must be a measured cut evidence pin");
    };
    assert_eq!((span.start().value(), span.end().value()), (5, 7));
    assert!(algorithm.contains(&format!("edition={edition}")));
    assert_eq!(session.engine().graph_builds(), 1);
    assert!(session.undo().unwrap());
    assert_eq!(session.project(), &before);
}

fn select_cut(
    session: &synvelis_workspace::ProjectSession,
    epoch: u64,
) -> (CutReview, synvelis_workspace::picture_cuts::CutCandidateKey) {
    let mut review = CutReview::begin(
        session.controller(),
        SourceId::new(4),
        epoch,
        48_000,
        CutThreshold::default(),
    )
    .unwrap();
    for (pts, y) in [(5, DARK), (6, LIGHT)] {
        review
            .push(digest(), epoch, Some(plane(pts, y, ColorRange::Full)))
            .unwrap();
    }
    let page = review
        .review_page(session.controller(), epoch, &(2320..2321), 0)
        .unwrap();
    assert_eq!(page.total(), 1);
    (review, page.rows()[0].key)
}

#[test]
fn a_saved_copy_does_not_inherit_an_old_cut_review_or_its_selection() {
    use synvelis_workspace::ProjectSession;

    let mut original = ProjectSession::new(session(false));
    let epoch = 17;
    let (review, selected) = select_cut(&original, epoch);
    let mut store = InMemoryStore::new();
    original.save_snapshot(&mut store).unwrap();
    let mut replacement = ProjectController::new(
        Project::new(ProjectId::new(99), "reopening the saved picture"),
        Box::new(CounterIdGenerator::new(1)),
    );
    replacement.load(&store).unwrap();
    let mut replacement = ProjectSession::new(replacement);
    let revision = original.revision();
    let saved = original.project().clone();
    assert_eq!(replacement.revision(), revision);
    assert_eq!(replacement.project(), &saved);

    // The engine must not be notified, even if the old selection was
    // captured against exactly the same saved media and analysis epoch.
    assert_eq!(
        replacement.accept_picture_cut_candidates(&review, epoch, &[selected]),
        Err(CutError::Stale)
    );
    assert_eq!(replacement.revision(), revision);
    assert_eq!(replacement.project(), &saved);
    assert_eq!(replacement.engine().graph_builds(), 0);
    assert!(matches!(
        review.review_page(replacement.controller(), epoch, &(2320..2321), 0),
        Err(CutError::Stale)
    ));

    // The original still owns its selection. The replacement can independently
    // review, choose and commit the same detected position, not reuse its key.
    original
        .accept_picture_cut_candidates(&review, epoch, &[selected])
        .unwrap();
    let (fresh, new_key) = select_cut(&replacement, epoch);
    replacement
        .accept_picture_cut_candidates(&fresh, epoch, &[new_key])
        .unwrap();
    assert_eq!(original.project().cues.len(), 1);
    assert_eq!(replacement.project().cues.len(), 1);
    assert_eq!(replacement.engine().graph_builds(), 1);
    assert!(replacement.undo().unwrap());
    assert_eq!(replacement.project(), &saved);
}

#[test]
fn reload_retires_cut_selections_while_save_and_failed_load_keep_them() {
    use synvelis_workspace::ProjectSession;

    let mut session = ProjectSession::new(session(false));
    let epoch = 18;
    let (review, selected) = select_cut(&session, epoch);
    let (other_review, other_key) = select_cut(&session, epoch);
    let mut store = InMemoryStore::new();
    assert!(session.controller_mut().load(&store).is_err());
    session.save_snapshot(&mut store).unwrap();
    let saved = session.project().clone();
    let revision = session.revision();

    session
        .accept_picture_cut_candidates(&review, epoch, &[selected])
        .unwrap();
    assert_eq!(session.engine().graph_builds(), 1);
    assert!(session.undo().unwrap());
    assert_eq!(session.engine().graph_builds(), 2);
    session.controller_mut().load(&store).unwrap();
    assert_eq!(session.revision(), revision);
    assert_eq!(session.project(), &saved);
    assert_eq!(
        session.accept_picture_cut_candidates(&other_review, epoch, &[other_key]),
        Err(CutError::Stale)
    );
    assert_eq!(session.revision(), revision);
    assert_eq!(session.project(), &saved);
    assert_eq!(session.engine().graph_builds(), 2);
}

// Real uncompressed EBML wire fixture from player/tests/matroska_picture_ingress.rs:
// video TrackNumbers 2 and 7, unequal TrackUIDs, only #7 covers the trim.
const NATIVE_MKV: &[u8] = &[
    0x1a, 0x45, 0xdf, 0xa3, 0xa3, 0x42, 0x82, 0x88, 0x6d, 0x61, 0x74, 0x72, 0x6f, 0x73, 0x6b, 0x61,
    0x42, 0x87, 0x81, 0x04, 0x42, 0x85, 0x81, 0x02, 0x42, 0x86, 0x81, 0x01, 0x42, 0xf7, 0x81, 0x01,
    0x42, 0xf2, 0x81, 0x04, 0x42, 0xf3, 0x81, 0x08, 0x18, 0x53, 0x80, 0x67, 0x40, 0xe7, 0x15, 0x49,
    0xa9, 0x66, 0x9b, 0x4d, 0x80, 0x87, 0x66, 0x69, 0x78, 0x74, 0x75, 0x72, 0x65, 0x57, 0x41, 0x87,
    0x66, 0x69, 0x78, 0x74, 0x75, 0x72, 0x65, 0x2a, 0xd7, 0xb1, 0x83, 0x0f, 0x42, 0x40, 0x16, 0x54,
    0xae, 0x6b, 0x40, 0x95, 0xae, 0xc8, 0xd7, 0x81, 0x02, 0x73, 0xc5, 0x81, 0x66, 0x83, 0x81, 0x01,
    0x86, 0x8e, 0x56, 0x5f, 0x55, 0x4e, 0x43, 0x4f, 0x4d, 0x50, 0x52, 0x45, 0x53, 0x53, 0x45, 0x44,
    0x23, 0xe3, 0x83, 0x84, 0x02, 0x62, 0x5a, 0x00, 0xe0, 0xa4, 0xb0, 0x81, 0x02, 0xba, 0x81, 0x02,
    0x2e, 0xb5, 0x24, 0x84, 0x49, 0x34, 0x32, 0x30, 0x55, 0xb0, 0x90, 0x55, 0xb1, 0x81, 0x01, 0x55,
    0xba, 0x81, 0x01, 0x55, 0xb9, 0x81, 0x02, 0x55, 0xbb, 0x81, 0x01, 0x9a, 0x81, 0x02, 0xae, 0xc9,
    0xd7, 0x81, 0x07, 0x73, 0xc5, 0x82, 0x03, 0x85, 0x83, 0x81, 0x01, 0x86, 0x8e, 0x56, 0x5f, 0x55,
    0x4e, 0x43, 0x4f, 0x4d, 0x50, 0x52, 0x45, 0x53, 0x53, 0x45, 0x44, 0x23, 0xe3, 0x83, 0x84, 0x02,
    0x62, 0x5a, 0x00, 0xe0, 0xa4, 0xb0, 0x81, 0x02, 0xba, 0x81, 0x02, 0x2e, 0xb5, 0x24, 0x84, 0x49,
    0x34, 0x32, 0x30, 0x55, 0xb0, 0x90, 0x55, 0xb1, 0x81, 0x01, 0x55, 0xba, 0x81, 0x01, 0x55, 0xb9,
    0x81, 0x02, 0x55, 0xbb, 0x81, 0x01, 0x9a, 0x81, 0x02, 0x1f, 0x43, 0xb6, 0x75, 0xa7, 0xe7, 0x81,
    0xc8, 0xa3, 0x8a, 0x82, 0x00, 0x00, 0x80, 0x63, 0x62, 0x61, 0x60, 0x80, 0x80, 0xa3, 0x8a, 0x87,
    0x00, 0x00, 0x80, 0x14, 0x14, 0xe6, 0xe6, 0x80, 0x80, 0xa3, 0x8a, 0x87, 0x00, 0x28, 0x80, 0xe6,
    0xe6, 0x14, 0x14, 0x80, 0x80,
];

fn mixed_native_mkv() -> Vec<u8> {
    // Add real mono 48kHz PCM audio as TrackNumber 1 before both video
    // tracks and one interleaved PCM block. The Project ordinal is still
    // video-only and must select TrackNumber 7 (not ordinal + 1).
    let mut bytes = NATIVE_MKV.to_vec();
    let audio = [
        0xae, 0xa8, 0xd7, 0x81, 0x01, 0x73, 0xc5, 0x81, 0x01, 0x83, 0x81, 0x02, 0x86, 0x8d, b'A',
        b'_', b'P', b'C', b'M', b'/', b'I', b'N', b'T', b'/', b'L', b'I', b'T', 0xe1, 0x8d, 0xb5,
        0x84, 0x47, 0x3b, 0x80, 0x00, 0x9f, 0x81, 0x01, 0x62, 0x64, 0x81, 0x10,
    ];
    let block = [0xa3, 0x86, 0x81, 0x00, 0x00, 0x80, 0x00, 0x00];
    let tracks = bytes
        .windows(6)
        .position(|b| b == [0x16, 0x54, 0xae, 0x6b, 0x40, 0x95])
        .unwrap();
    bytes[tracks + 5] += u8::try_from(audio.len()).unwrap();
    bytes.splice(tracks + 6..tracks + 6, audio);
    let cluster = bytes
        .windows(8)
        .position(|b| b == [0x1f, 0x43, 0xb6, 0x75, 0xa7, 0xe7, 0x81, 0xc8])
        .unwrap();
    bytes[cluster + 4] += u8::try_from(block.len()).unwrap();
    bytes.splice(cluster + 8..cluster + 8, block);
    let segment = bytes
        .windows(6)
        .position(|b| b == [0x18, 0x53, 0x80, 0x67, 0x40, 0xe7])
        .unwrap();
    let encoded_size = 0x40e7_u16 + u16::try_from(audio.len() + block.len()).unwrap();
    bytes[segment + 4..segment + 6].copy_from_slice(&encoded_size.to_be_bytes());
    bytes
}

fn native_session(
    root: &std::path::Path,
    bytes: &[u8],
    stream_id: u32,
    start: i64,
    duration: i64,
) -> synvelis_workspace::ProjectSession {
    let digest = ContentDigest::sha256(bytes);
    let spelling = digest.to_string();
    let parent = root.join("blobs/sha256");
    std::fs::create_dir_all(&parent).unwrap();
    std::fs::write(
        parent.join(spelling.strip_prefix("sha256:").unwrap()),
        bytes,
    )
    .unwrap();
    synvelis_workspace::ProjectSession::new(session_for_asset(
        false,
        start,
        duration,
        PictureClock { num: 1, den: 25 },
        digest,
        stream_id,
    ))
}

#[test]
fn real_mixed_matroska_review_table_adopts_exact_cue_and_undo() {
    let root =
        synvelis_test_support::test_tmp_dir().join(format!("sv-native-cut-{}", std::process::id()));
    let bytes = mixed_native_mkv();
    let mut session = native_session(&root, &bytes, 1, 5, 2);
    let before = session.project().clone();
    let prepare = |session: &synvelis_workspace::ProjectSession| {
        session
            .prepare_native_picture_cuts(SourceId::new(4), 8, 48000, CutThreshold::default())
            .unwrap()
    };
    let request = prepare(&session);
    let worker_root = root.clone();
    let result = std::thread::spawn(move || request.run(&worker_root))
        .join()
        .unwrap()
        .unwrap();
    let review = result.finish(session.controller(), 8).unwrap();
    let page = review
        .review_page(session.controller(), 8, &(0..10_000), 0)
        .unwrap();
    assert_eq!(page.total(), 1);
    let row = page.rows()[0];
    let p = row.evidence;
    assert_eq!((p.previous_frame, p.current_frame), (5, 6));
    assert_eq!(
        (p.delta.raw_sad, p.delta.clipped_sad, p.delta.denominator),
        (840, 840, 1020)
    );
    assert_eq!(
        p.delta.anchor_pts,
        MediaTime::new(200_000_000, TimeBase::new(1, 1_000_000_000).unwrap())
    );
    assert_eq!(
        p.delta.current_pts,
        MediaTime::new(240_000_000, TimeBase::new(1, 1_000_000_000).unwrap())
    );
    let mut epochs = AttachEpochAllocator::new();
    let mut host = ViewHost::new(ViewInstanceId::new(7).unwrap(), epochs.mint());
    host.mount(page.view_spec()).unwrap();
    let ComponentSpec::Table(table) = &host.spec().unwrap().root else {
        panic!("expected native review table");
    };
    let texts = table.rows[0]
        .iter()
        .map(|cell| match cell {
            Some(CellValue::Text(value)) => value.as_str(),
            _ => panic!("expected exact evidence"),
        })
        .collect::<Vec<_>>();
    assert_eq!(
        &texts[..7],
        &[
            "2320 @ 48000 Hz",
            "200000000 @ 1/1000000000 s",
            "240000000 @ 1/1000000000 s",
            "Full",
            "840",
            "840",
            "840/1020",
        ]
    );
    assert_eq!(session.project(), &before);
    assert_eq!(session.engine().graph_builds(), 0);

    // A replacement epoch and a cancellation after EOF both retire authority.
    assert_eq!(
        session.accept_picture_cut_candidates(&review, 9, &[row.key]),
        Err(CutError::Stale)
    );
    let stale_result = prepare(&session).run(&root).unwrap();
    assert!(matches!(
        stale_result.finish(session.controller(), 9),
        Err(CutError::Stale)
    ));
    let cancelled_request = prepare(&session);
    let cancel = cancelled_request.cancellation();
    let cancelled_review = cancelled_request
        .run(&root)
        .unwrap()
        .finish(session.controller(), 8)
        .unwrap();
    let cancelled_key = cancelled_review
        .review_page(session.controller(), 8, &(0..10_000), 0)
        .unwrap()
        .rows()[0]
        .key;
    cancel.cancel();
    assert_eq!(
        session.accept_picture_cut_candidates(&cancelled_review, 8, &[cancelled_key]),
        Err(CutError::Stale)
    );
    assert_eq!(session.project(), &before);

    session
        .accept_picture_cut_candidates(&review, 8, &[row.key])
        .unwrap();
    let cue = session.project().cues.values().next().unwrap();
    assert_eq!(session.project().cues.len(), 1);
    assert_eq!(
        cue.anchor,
        CueAnchor::Absolute {
            frame: 2320,
            rate: 48000,
        }
    );
    let synvelis_project::cue::CueOrigin::Analysis { span, .. } = &cue.origin else {
        panic!("expected source grid provenance");
    };
    assert_eq!((span.start().value(), span.end().value()), (5, 7));
    assert!(session.undo().unwrap());
    assert_eq!(session.project(), &before);
    assert_eq!(session.engine().graph_builds(), 2);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn real_mixed_matroska_refusals_never_return_partial_reviews() {
    use synvelis_workspace::picture_cuts::NativeCutError;

    let root = synvelis_test_support::test_tmp_dir()
        .join(format!("sv-native-cut-refuse-{}", std::process::id()));
    let bytes = mixed_native_mkv();
    let prepare = |session: &synvelis_workspace::ProjectSession| {
        session
            .prepare_native_picture_cuts(SourceId::new(4), 8, 48000, CutThreshold::default())
            .unwrap()
    };
    // The actual other video exists, but only has one picture. Missing
    // ordinals, missing trim head and EOF before trim end are refusals.
    for (stream, start, duration) in [(0, 5, 2), (1, 4, 3), (1, 5, 3)] {
        let session = native_session(&root, &bytes, stream, start, duration);
        assert!(matches!(
            prepare(&session).run(&root),
            Err(NativeCutError::Incomplete)
        ));
        assert!(session.project().cues.is_empty());
    }
    let session = native_session(&root, &bytes, 2, 5, 2);
    assert!(matches!(
        prepare(&session).run(&root),
        Err(NativeCutError::Input(_))
    ));

    let second_block = bytes
        .windows(6)
        .position(|b| b == [0xa3, 0x8a, 0x87, 0x00, 0x28, 0x80])
        .unwrap();
    for tick in [0, 41, 80] {
        let mut fixture = bytes.clone();
        fixture[second_block + 4] = tick;
        let session = native_session(&root, &fixture, 1, 5, 2);
        assert!(matches!(
            prepare(&session).run(&root),
            Err(NativeCutError::Decode(_))
        ));
    }

    // Remove the selected track's explicit Y' range, without changing lengths.
    let range = bytes
        .windows(4)
        .rposition(|b| b == [0x55, 0xb9, 0x81, 0x02])
        .unwrap();
    let mut fixture = bytes.clone();
    fixture[range + 1] = 0xb8;
    let session = native_session(&root, &fixture, 1, 5, 2);
    assert!(prepare(&session).run(&root).is_err());

    let mut session = native_session(&root, &bytes, 1, 5, 2);
    let request = prepare(&session);
    request.cancellation().cancel();
    assert!(matches!(request.run(&root), Err(NativeCutError::Cancelled)));
    let result = prepare(&session).run(&root).unwrap();
    PictureReview::prepare(session.controller(), None)
        .unwrap()
        .accept(session.controller_mut())
        .unwrap();
    assert!(matches!(
        result.finish(session.controller(), 8),
        Err(CutError::Stale)
    ));

    let session = native_session(&root, &bytes, 1, 5, 2);
    let request = prepare(&session);
    let digest = ContentDigest::sha256(&bytes).to_string();
    std::fs::write(
        root.join("blobs/sha256")
            .join(digest.strip_prefix("sha256:").unwrap()),
        b"replaced media",
    )
    .unwrap();
    assert!(matches!(request.run(&root), Err(NativeCutError::Input(_))));
    assert!(session.project().cues.is_empty());
    std::fs::remove_dir_all(root).unwrap();
}

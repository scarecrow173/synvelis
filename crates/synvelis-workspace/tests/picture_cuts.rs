//! #1064: actual RF planar YUV kernels, never a compositor screenshot.
use ruviform_media_core::{MediaTime, TimeBase};
use ruviform_video_core::{
    ColorInfo, ColorPrimaries, ColorRange, MatrixCoefficients, PixelFormat,
    TransferCharacteristics, VideoFrame,
};
use synvelis_project::{
    Asset, AssetId, CounterIdGenerator, Project, ProjectController, ProjectId, Source, SourceId,
    SourceState,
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
    let mut p = Project::new(ProjectId::new(2), "cuts");
    let asset_id = AssetId::new(3);
    p.assets.insert(
        asset_id,
        Asset {
            id: asset_id,
            digest: digest().to_string(),
        },
    );
    let id = SourceId::new(4);
    p.sources.insert(
        id,
        Source {
            id,
            asset_id,
            content_digest: digest().to_string(),
            state: SourceState::Verified,
        },
    );
    let mut c = ProjectController::new(p, Box::new(CounterIdGenerator::new(5)));
    let clock = PictureClock { num: 1, den: 25 };
    let clip = PictureRef {
        asset_id,
        asset_digest: digest(),
        stream_id: 0,
        source_time_base: clock,
        source_in: 5,
        duration: 8,
        source_end: 30,
        vfr: vfr.then(|| vec![PtsInterval { start: 5, end: 7 }]),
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
    let mut f = VideoFrame::new_owned(
        PixelFormat::Yuv420p,
        2,
        2,
        MediaTime::new(t, TimeBase::new(1, 25).unwrap()),
    )
    .unwrap();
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

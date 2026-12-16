//! #1040: real Rust AVI decode and controlled VFR samples. No OS painting.
use ruviform_media_core::{MediaTime, TimeBase};
use ruviform_video_core::{PixelFormat, VideoFrame};
use synvelis_player::picture::{PictureError, PictureFollower};
use synvelis_project::{
    Asset, AssetId, CounterIdGenerator, Project, ProjectController, ProjectId,
    picture::{
        PictureClock, PictureEditV1, PictureItem, PictureOrigin, PictureRef, PictureReview,
        PtsInterval,
    },
    snapshot::ContentDigest,
};
fn riff(tag: [u8; 4], v: &[u8]) -> Vec<u8> {
    let mut b = Vec::from(tag);
    b.extend(u32::try_from(v.len()).unwrap().to_le_bytes());
    b.extend(v);
    if !v.len().is_multiple_of(2) {
        b.push(0);
    }
    b
}
fn list(kind: [u8; 4], chunks: Vec<Vec<u8>>) -> Vec<u8> {
    let mut body = Vec::from(kind);
    body.extend(chunks.into_iter().flatten());
    riff(*b"LIST", &body)
}
fn words(fields: &[(usize, u32)]) -> [u8; 56] {
    let mut b = [0; 56];
    for &(i, value) in fields {
        b[i..i + 4].copy_from_slice(&value.to_le_bytes());
    }
    b
}
fn avi() -> Vec<u8> {
    // Four uncompressed 2x2 DIBs. Both raster rows have identical pixels;
    // blue and green are independent markers, red increments every frame.
    let head = words(&[(0, 40_000), (16, 4), (24, 1), (32, 2), (36, 2)]);
    let mut stream = words(&[(20, 1), (24, 25), (32, 4)]);
    stream[0..4].copy_from_slice(b"vids");
    let dib = words(&[(0, 40), (4, 2), (8, 2), (12, (24 << 16) | 1), (20, 16)]);
    let hdrl = list(
        *b"hdrl",
        vec![
            riff(*b"avih", &head),
            list(
                *b"strl",
                vec![riff(*b"strh", &stream), riff(*b"strf", &dib[..40])],
            ),
        ],
    );
    let frames = (21..25)
        .map(|red| riff(*b"00db", &[3, 7, red, 3, 7, red, 0, 0].repeat(2)))
        .collect();
    riff(
        *b"RIFF",
        &[b"AVI ".to_vec(), hdrl, list(*b"movi", frames)].concat(),
    )
}
fn session(data: &[u8], stream_id: u32, vfr: bool) -> ProjectController {
    let mut p = Project::new(ProjectId::new(75), "reference");
    let id = AssetId::new(4);
    let digest = ContentDigest::sha256(data);
    p.assets.insert(
        id,
        Asset {
            id,
            digest: digest.to_string(),
        },
    );
    let mut c = ProjectController::new(p, Box::new(CounterIdGenerator::new(5)));
    let clock = PictureClock { num: 1, den: 25 };
    let r = PictureRef {
        asset_id: id,
        asset_digest: digest,
        stream_id,
        source_time_base: clock,
        source_in: 0,
        duration: 4,
        source_end: 4,
        vfr: vfr.then(|| {
            vec![
                PtsInterval { start: 0, end: 1 },
                PtsInterval { start: 1, end: 4 },
            ]
        }),
    };
    let edition = PictureEditV1 {
        origin: PictureOrigin::Sample {
            frame: 4800,
            rate: 48_000,
        },
        sequence_clock: clock,
        items: vec![PictureItem::Clip(r)],
    };
    PictureReview::prepare(&c, Some(edition))
        .unwrap()
        .accept(&mut c)
        .unwrap();
    c
}
#[test]
fn actual_avi_reaches_only_due_frames_and_seeks_drop_old_success() {
    let input = avi();
    let c = session(&input, 0, false);
    let mut f = PictureFollower::bind(&c).unwrap();
    assert!(f.request(&c, 4799, 48000).unwrap().is_none());
    for i in 0..4 {
        let sample = 4800 + i * 1920;
        let ask = f.request(&c, sample, 48000).unwrap().unwrap();
        assert!(f.present(&c, sample, 48000).unwrap().is_none());
        let response = ask.decode_avi(input.clone(), 64, &|| false).unwrap();
        f.receive(&c, response).unwrap();
        let display = f.present(&c, sample + 1919, 48000).unwrap().unwrap();
        assert_eq!(
            display.plane(0).unwrap().row(0).unwrap()[..4],
            [u8::try_from(21 + i).unwrap(), 7, 3, 255]
        );
        assert!(f.buffered() <= 3);
    }
    assert_eq!(f.buffered(), 3);
    assert!(f.present(&c, 12480, 48000).unwrap().is_none());
    let late = f
        .request(&c, 4800, 48000)
        .unwrap()
        .unwrap()
        .decode_avi(input, 64, &|| false)
        .unwrap();
    f.seek().unwrap();
    assert_eq!(f.receive(&c, late), Err(PictureError::Stale));
    assert!(f.present(&c, 4800, 48000).unwrap().is_none());
    assert!(c.live().clips.is_empty() && c.live().tracks.is_empty());
}
#[test]
fn bad_input_missing_pts_no_selected_stream_and_cancellation_do_not_show_an_image() {
    let data = avi();
    let c = session(&data, 2, false);
    let f = PictureFollower::bind(&c).unwrap();
    let r = f.request(&c, 4800, 48000).unwrap().unwrap();
    assert_eq!(
        r.decode_avi(data.clone(), 64, &|| false).err(),
        Some(PictureError::NoVideo)
    );
    assert_eq!(
        r.decode_avi(vec![0], 64, &|| false).err(),
        Some(PictureError::Corrupt)
    );
    assert_eq!(
        r.decode_avi(data, 64, &|| true).err(),
        Some(PictureError::Interrupted)
    );
    assert_eq!(
        r.complete(r.target().digest, 2, None).err(),
        Some(PictureError::MissingPts)
    );
    assert_eq!(f.buffered(), 0);
}
#[test]
fn unequal_vfr_pts_and_replacement_guard() {
    let mut c = session(b"controlled", 0, true);
    let mut f = PictureFollower::bind(&c).unwrap();
    let r = f.request(&c, 6720, 48000).unwrap().unwrap();
    let time = MediaTime::new(1, TimeBase::new(1, 25).unwrap());
    let response = || {
        r.complete(
            r.target().digest,
            0,
            Some(VideoFrame::new_owned(PixelFormat::Rgba8, 2, 2, time).unwrap()),
        )
        .unwrap()
    };
    f.receive(&c, response()).unwrap();
    assert!(f.present(&c, 6719, 48000).unwrap().is_none());
    assert!(f.present(&c, 12479, 48000).unwrap().is_some());
    assert!(f.present(&c, 12480, 48000).unwrap().is_none());
    let mut replacement = PictureFollower::bind(&c).unwrap();
    assert_eq!(
        replacement.receive(&c, response()),
        Err(PictureError::Stale)
    );
    PictureReview::prepare(&c, None)
        .unwrap()
        .accept(&mut c)
        .unwrap();
    assert_eq!(f.receive(&c, response()), Err(PictureError::Stale));
}

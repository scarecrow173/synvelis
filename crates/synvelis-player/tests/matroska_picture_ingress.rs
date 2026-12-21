//! Native, uncompressed Matroska wire fixture; no `VideoFrame` injection.
//! Two video tracks have nonconsecutive track numbers (2, 7). The chosen
//! native I420 track uses BT.709 full range, progressive 2x2 pictures,
//! 1 ms container ticks, 200 ms cluster origin and 40 ms frame spacing.

use std::sync::atomic::AtomicBool;

use ruviform_io_symphonia::{MatroskaI420Error, MatroskaI420Step};
use ruviform_media_core::TimeBase;
use ruviform_video_core::PixelFormat;
use synvelis_player::matroska_picture::{
    MatroskaCfrError, MatroskaCfrStep, MatroskaPictureError, MatroskaTrackPin,
    VerifiedMatroskaPicture,
};
use synvelis_project::snapshot::ContentDigest;

const MKV: &[u8] = &[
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

#[test]
fn reads_selected_native_i420_and_preserves_source_pts_from_verified_file() {
    let root =
        synvelis_test_support::test_tmp_dir().join(format!("sv-matroska-{}", std::process::id()));
    let parent = root.join("blobs/sha256");
    std::fs::create_dir_all(&parent).unwrap();
    let digest = ContentDigest::sha256(MKV);
    let spelling = digest.to_string();
    let path = parent.join(spelling.strip_prefix("sha256:").unwrap());
    std::fs::write(&path, MKV).unwrap();
    let cancel = AtomicBool::new(false);
    let file = VerifiedMatroskaPicture::read(&root, digest, &cancel).unwrap();

    // An existing different video track does not prove the chosen UID.
    assert!(matches!(
        file.open(
            MatroskaTrackPin {
                number: 2,
                uid: 901
            },
            &cancel
        ),
        Err(MatroskaPictureError::TrackMismatch)
    ));
    assert!(matches!(
        file.open(
            MatroskaTrackPin {
                number: 7,
                uid: 901
            },
            &AtomicBool::new(true)
        ),
        Err(MatroskaPictureError::Decode(MatroskaI420Error::Cancelled))
    ));

    // Mutating the source does not mutate the detached verified snapshot.
    std::fs::write(&path, b"not the same content").unwrap();
    assert!(matches!(
        VerifiedMatroskaPicture::read(&root, digest, &cancel),
        Err(MatroskaPictureError::Blob(_))
    ));
    let mut reader = file
        .open(
            MatroskaTrackPin {
                number: 7,
                uid: 901,
            },
            &cancel,
        )
        .unwrap();
    let mut images = Vec::new();
    let mut ended = false;
    for _ in 0..8 {
        match reader.step().unwrap() {
            MatroskaI420Step::Progress => {}
            MatroskaI420Step::End => {
                ended = true;
                break;
            }
            MatroskaI420Step::Frame(frame) => {
                assert_eq!(frame.format(), PixelFormat::Yuv420p);
                assert_eq!(frame.pts().base(), TimeBase::new(1, 1_000_000_000).unwrap());
                let plane = frame.plane(0).unwrap();
                let rows = [plane.row(0).unwrap(), plane.row(1).unwrap()].concat();
                images.push((frame.pts().value(), rows));
            }
            _ => panic!("unexpected reader step"),
        }
    }
    assert!(ended, "must reach the native reader's EOF (not a refusal)");
    assert_eq!(
        images,
        [
            (200_000_000, vec![20, 20, 230, 230]),
            (240_000_000, vec![230, 230, 20, 20]),
        ]
    );
    let first = &images[0].1;
    let second = &images[1].1;
    let sad: u16 = first
        .iter()
        .zip(second)
        .map(|(&a, &b)| u16::from(a.abs_diff(b)))
        .sum();
    assert_eq!((sad, first.len() * 255), (840, 1020));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn native_cfr_positions_are_exact_and_keep_original_pts() {
    let root = synvelis_test_support::test_tmp_dir()
        .join(format!("sv-matroska-cfr-{}", std::process::id()));
    let parent = root.join("blobs/sha256");
    std::fs::create_dir_all(&parent).unwrap();
    let load = |bytes: &[u8], cancel: &AtomicBool| {
        let digest = ContentDigest::sha256(bytes);
        let spelling = digest.to_string();
        std::fs::write(
            parent.join(spelling.strip_prefix("sha256:").unwrap()),
            bytes,
        )
        .unwrap();
        VerifiedMatroskaPicture::read(&root, digest, cancel).unwrap()
    };
    let cancel = AtomicBool::new(false);
    let pin = MatroskaTrackPin {
        number: 7,
        uid: 901,
    };
    let grid = TimeBase::new(1, 25).unwrap();
    let file = load(MKV, &cancel);
    assert!(matches!(
        file.open_cfr(pin, TimeBase::new(1, 30).unwrap(), &cancel),
        Err(MatroskaCfrError::Timing)
    ));

    let mut reader = file.open_cfr(pin, grid, &cancel).unwrap();
    let mut evidence = Vec::new();
    let mut eof = false;
    for _ in 0..8 {
        match reader.step().unwrap() {
            MatroskaCfrStep::Progress => {}
            MatroskaCfrStep::Frame(frame) => {
                evidence.push((frame.frame_index, frame.source.pts().value()));
            }
            MatroskaCfrStep::End => {
                eof = true;
                break;
            }
        }
    }
    assert!(eof);
    assert_eq!(evidence, [(5, 200_000_000), (6, 240_000_000)]);

    let second_block = MKV
        .windows(6)
        .position(|b| b == [0xa3, 0x8a, 0x87, 0x00, 0x28, 0x80])
        .unwrap();
    for (tick, rejected_by_native) in [(0, true), (41, false), (80, false)] {
        // Duplicate, fractional and missing lattice positions, respectively.
        let mut fixture = MKV.to_vec();
        fixture[second_block + 4] = tick;
        let file = load(&fixture, &cancel);
        let mut reader = file.open_cfr(pin, grid, &cancel).unwrap();
        let mut count = 0;
        for _ in 0..8 {
            match reader.step() {
                Ok(MatroskaCfrStep::Progress) => {}
                Ok(MatroskaCfrStep::Frame(_)) => count += 1,
                Err(MatroskaCfrError::Timing) if !rejected_by_native => break,
                Err(MatroskaCfrError::Native(_)) if rejected_by_native => break,
                _ => panic!("expected a timing refusal, not EOF or another error"),
            }
        }
        assert_eq!(count, 1);
        assert!(reader.step().is_err(), "refusal must be terminal");
    }
    std::fs::remove_dir_all(root).unwrap();
}

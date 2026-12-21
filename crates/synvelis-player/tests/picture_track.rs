//! #1040: real Rust AVI decode and controlled VFR samples. No OS painting.
use ruviform_media_core::{MediaTime, TimeBase};
use ruviform_video_core::{PixelFormat, VideoFrame};
use synvelis_player::picture::{IndexedAviPrepareError, PictureError, PictureFollower};
use synvelis_project::{
    Asset, AssetId, CounterIdGenerator, InMemoryStore, Project, ProjectController, ProjectId,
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
    video_avi(1, 25, 4, 40_000, [0; 4])
}
fn video_avi(scale: u32, rate: u32, count: u8, micros: u32, encoding: [u8; 4]) -> Vec<u8> {
    // Uncompressed 2x2 DIBs unless explicitly asking for an unsupported codec. Both raster rows have identical pixels;
    // blue and green are independent markers, red increments every frame.
    let head = words(&[
        (0, micros),
        (16, u32::from(count)),
        (24, 1),
        (32, 2),
        (36, 2),
    ]);
    let mut stream = words(&[(20, scale), (24, rate), (32, u32::from(count))]);
    stream[0..4].copy_from_slice(b"vids");
    let mut dib = words(&[(0, 40), (4, 2), (8, 2), (12, (24 << 16) | 1), (20, 16)]);
    dib[16..20].copy_from_slice(&encoding);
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
    let frames = (21..21 + count)
        .map(|red| riff(*b"00db", &[3, 7, red, 3, 7, red, 0, 0].repeat(2)))
        .collect();
    riff(
        *b"RIFF",
        &[b"AVI ".to_vec(), hdrl, list(*b"movi", frames)].concat(),
    )
}
fn indexed_avi() -> Vec<u8> {
    let source = avi();
    let mut body = source[8..].to_vec();
    // Relative to the movi FourCC: first 00db header starts at +4.
    // Every 2x2 DIB has 16 bytes plus its 8-byte chunk header.
    let mut index = Vec::new();
    for i in 0..4_u32 {
        index.extend_from_slice(b"00db");
        index.extend_from_slice(&0x10_u32.to_le_bytes());
        index.extend_from_slice(&(4 + 24 * i).to_le_bytes());
        index.extend_from_slice(&16_u32.to_le_bytes());
    }
    body.extend(riff(*b"idx1", &index));
    riff(*b"RIFF", &body)
}
fn session(data: &[u8], stream_id: u32, vfr: bool) -> ProjectController {
    session_clock(data, stream_id, vfr, PictureClock { num: 1, den: 25 })
}
fn session_clock(data: &[u8], stream_id: u32, vfr: bool, clock: PictureClock) -> ProjectController {
    session_span(data, stream_id, vfr, clock, 4800, 4)
}
fn session_span(
    data: &[u8],
    stream_id: u32,
    vfr: bool,
    clock: PictureClock,
    origin: i64,
    frames: i64,
) -> ProjectController {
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
    let r = PictureRef {
        asset_id: id,
        asset_digest: digest,
        stream_id,
        source_time_base: clock,
        source_in: 0,
        duration: frames,
        source_end: frames,
        vfr: vfr.then(|| {
            vec![
                PtsInterval { start: 0, end: 1 },
                PtsInterval {
                    start: 1,
                    end: frames,
                },
            ]
        }),
    };
    let edition = PictureEditV1 {
        origin: PictureOrigin::Sample {
            frame: origin,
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

#[test]
fn actual_indexed_avi_late_frame_exceeds_lazy_poll_budget() {
    let input = indexed_avi();
    let c = session(&input, 0, false);
    let mut follower = PictureFollower::bind(&c).unwrap();
    let last = 4800 + 3 * 1920;
    let request = follower.request(&c, last, 48_000).unwrap().unwrap();
    assert_eq!(
        request.decode_avi(input.clone(), 2, &|| false).err(),
        Some(PictureError::Interrupted)
    );
    assert!(follower.present(&c, last, 48_000).unwrap().is_none());
    let lazy = request.decode_avi(input, 64, &|| false).unwrap();
    follower.receive(&c, lazy).unwrap();
    let result = follower.present(&c, last, 48_000).unwrap().unwrap();
    assert_eq!(
        result.pts(),
        MediaTime::new(3, TimeBase::new(1, 25).unwrap())
    );
    assert_eq!(
        result.plane(0).unwrap().row(0).unwrap()[..4],
        [24, 7, 3, 255]
    );
}

#[test]
fn prepared_indexed_avi_lands_in_two_polls_and_never_adopts_an_old_seek() {
    let input = indexed_avi();
    let c = session(&input, 0, false);
    let mut follower = PictureFollower::bind(&c).unwrap();
    let last = 4800 + 3 * 1920;
    let last_request = follower.request(&c, last, 48_000).unwrap().unwrap();
    let mut worker = last_request
        .prepare_indexed_avi(input.clone(), input.len(), &|| false)
        .unwrap();
    assert_eq!(
        worker.decode(last_request, 1, &|| false).err(),
        Some(PictureError::Interrupted)
    );
    assert_eq!(
        worker.decode(last_request, 2, &|| true).err(),
        Some(PictureError::Interrupted)
    );
    let late = worker.decode(last_request, 2, &|| false).unwrap();
    follower.seek().unwrap();
    assert_eq!(follower.receive(&c, late), Err(PictureError::Stale));
    assert!(follower.present(&c, last, 48_000).unwrap().is_none());

    // Same prepared bytes, new project seek epoch; includes forward,
    // backward and repeat. Only a current result may be shown.
    for (sample, tick, red) in [(last, 3, 24), (4800, 0, 21), (4800, 0, 21), (last, 3, 24)] {
        let request = follower.request(&c, sample, 48_000).unwrap().unwrap();
        follower
            .receive(&c, worker.decode(request, 2, &|| false).unwrap())
            .unwrap();
        let frame = follower.present(&c, sample, 48_000).unwrap().unwrap();
        assert_eq!(
            frame.pts(),
            MediaTime::new(tick, TimeBase::new(1, 25).unwrap())
        );
        assert_eq!(
            frame.plane(0).unwrap().row(0).unwrap()[..4],
            [red, 7, 3, 255]
        );
    }
    assert!(follower.present(&c, 12480, 48_000).unwrap().is_none());
    assert!(c.live().clips.is_empty() && c.live().tracks.is_empty());
}

#[test]
fn indexed_avi_does_not_fallback_on_unverified_index_or_replace_a_missing_pts() {
    let input = indexed_avi();
    let request_for = |bytes: &[u8], stream| {
        let c = session(bytes, stream, false);
        PictureFollower::bind(&c)
            .unwrap()
            .request(&c, 4800, 48_000)
            .unwrap()
            .unwrap()
    };
    let valid = request_for(&input, 0);
    assert_eq!(
        valid
            .prepare_indexed_avi(input.clone(), input.len() - 1, &|| false)
            .err(),
        Some(IndexedAviPrepareError::InputTooLarge)
    );
    assert_eq!(
        valid
            .prepare_indexed_avi(input.clone(), input.len(), &|| true)
            .err(),
        Some(IndexedAviPrepareError::Picture(PictureError::Interrupted))
    );
    let ordinary = avi();
    let unindexed = request_for(&ordinary, 0);
    assert_eq!(
        unindexed
            .prepare_indexed_avi(ordinary.clone(), ordinary.len(), &|| false)
            .err(),
        Some(IndexedAviPrepareError::IndexUnavailable)
    );
    assert!(unindexed.decode_avi(ordinary, 2, &|| false).is_ok());

    let mut bad_index = input.clone();
    let first_entry_size = bad_index.len() - 64 + 12;
    bad_index[first_entry_size] ^= 1;
    assert_eq!(
        valid
            .prepare_indexed_avi(bad_index.clone(), bad_index.len(), &|| false)
            .err(),
        Some(IndexedAviPrepareError::Picture(PictureError::Corrupt))
    );
    let malformed = request_for(&bad_index, 0);
    assert_eq!(
        malformed
            .prepare_indexed_avi(bad_index.clone(), bad_index.len(), &|| false)
            .err(),
        Some(IndexedAviPrepareError::Picture(PictureError::Corrupt))
    );

    let mut worker = valid
        .prepare_indexed_avi(input.clone(), input.len(), &|| false)
        .unwrap();
    for foreign in [malformed, request_for(&input, 1)] {
        assert_eq!(
            worker.decode(foreign, 16, &|| false).err(),
            Some(PictureError::Corrupt)
        );
    }
    let c = session_clock(&input, 0, false, PictureClock { num: 1, den: 50 });
    let follower = PictureFollower::bind(&c).unwrap();
    let missing = follower.request(&c, 5760, 48_000).unwrap().unwrap();
    assert_eq!(missing.target().interval.start, 1);
    // 1/50 is between DIB's 0 and 1/25: neither may be substituted.
    assert_eq!(
        worker.decode(missing, 16, &|| false).err(),
        Some(PictureError::MissingPts)
    );
    assert!(worker.decode(valid, 2, &|| false).is_ok());
}

#[test]
fn ready_avi_frame_is_stale_for_an_independent_controller_at_the_same_revision() {
    let input = indexed_avi();
    let mut original = session(&input, 0, false);
    let mut store = InMemoryStore::new();
    original.save(&mut store).unwrap();

    let mut replacement = ProjectController::new(
        Project::new(ProjectId::new(76), "replacement"),
        Box::new(CounterIdGenerator::new(1)),
    );
    replacement.load(&store).unwrap();
    assert_eq!(original.live().project_id, replacement.live().project_id);
    assert_eq!(original.live_revision(), replacement.live_revision());
    assert_eq!(original.live().picture, replacement.live().picture);

    let sample = 6720;
    let mut follower = PictureFollower::bind(&original).unwrap();
    let request = follower.request(&original, sample, 48000).unwrap().unwrap();
    let mut worker = request
        .prepare_indexed_avi(input.clone(), input.len(), &|| false)
        .unwrap();
    let late = worker.decode(request, 2, &|| false).unwrap();
    assert_eq!(
        follower.receive(&replacement, late),
        Err(PictureError::Stale)
    );
    assert_eq!(follower.buffered(), 0);
    assert_eq!(
        follower.request(&replacement, sample, 48000).err(),
        Some(PictureError::Stale)
    );
    follower
        .receive(&original, worker.decode(request, 2, &|| false).unwrap())
        .unwrap();
    assert_eq!(
        follower.present(&replacement, sample, 48000).err(),
        Some(PictureError::Stale)
    );
    let displayed = follower.present(&original, sample, 48000).unwrap().unwrap();
    assert_eq!(
        displayed.plane(0).unwrap().row(0).unwrap()[..4],
        [22, 7, 3, 255]
    );

    let mut fresh = PictureFollower::bind(&replacement).unwrap();
    let request = fresh.request(&replacement, sample, 48000).unwrap().unwrap();
    fresh
        .receive(&replacement, worker.decode(request, 2, &|| false).unwrap())
        .unwrap();
    let displayed = fresh.present(&replacement, sample, 48000).unwrap().unwrap();
    assert_eq!(
        displayed.pts(),
        MediaTime::new(1, TimeBase::new(1, 25).unwrap())
    );
    assert_eq!(
        displayed.plane(0).unwrap().row(0).unwrap()[..4],
        [22, 7, 3, 255]
    );
}

#[test]
fn successful_reload_retires_avi_frames_but_save_and_failed_load_do_not() {
    let input = indexed_avi();
    let mut c = session(&input, 0, false);
    let initial_revision = c.live_revision();
    let initial_edition = c.live().picture.clone();
    let mut follower = PictureFollower::bind(&c).unwrap();
    let request = follower.request(&c, 4800, 48000).unwrap().unwrap();
    let mut worker = request
        .prepare_indexed_avi(input.clone(), input.len(), &|| false)
        .unwrap();
    follower
        .receive(&c, worker.decode(request, 2, &|| false).unwrap())
        .unwrap();

    let mut store = InMemoryStore::new();
    assert!(c.load(&store).is_err());
    assert!(follower.present(&c, 4800, 48000).unwrap().is_some());
    c.save(&mut store).unwrap();
    assert!(follower.present(&c, 4800, 48000).unwrap().is_some());
    let before_reload = worker.decode(request, 2, &|| false).unwrap();

    c.load(&store).unwrap();
    assert_eq!(c.live_revision(), initial_revision);
    assert_eq!(c.live().picture, initial_edition);
    assert_eq!(
        follower.present(&c, 4800, 48000).err(),
        Some(PictureError::Stale)
    );
    assert_eq!(
        follower.receive(&c, before_reload),
        Err(PictureError::Stale)
    );
}

#[test]
fn actual_ntsc_avi_uses_exact_audio_sample_boundaries_and_clears_the_end() {
    let input = video_avi(1001, 30_000, 6, 33_367, [0; 4]);
    let clock = PictureClock {
        num: 1001,
        den: 30_000,
    };
    for origin in [0, 4800] {
        let c = session_span(&input, 0, false, clock, origin, 6);
        let mut follower = PictureFollower::bind(&c).unwrap();
        for (sample, frame) in [(origin + 8007, 4), (origin + 8008, 5)] {
            let request = follower.request(&c, sample, 48_000).unwrap().unwrap();
            let result = request.decode_avi(input.clone(), 64, &|| false).unwrap();
            follower.receive(&c, result).unwrap();
            let display = follower.present(&c, sample, 48_000).unwrap().unwrap();
            assert_eq!(
                display.pts(),
                MediaTime::new(i64::from(frame), TimeBase::new(1001, 30_000).unwrap())
            );
            assert_eq!(
                display.plane(0).unwrap().row(0).unwrap()[..4],
                [21 + frame, 7, 3, 255]
            );
        }
        // 6 × 1001 × 48000 / 30000 = 9609.6 samples. Last integer sample
        // still within the half-open span is 9609; 9610 must clear.
        assert!(
            follower
                .present(&c, origin + 9609, 48_000)
                .unwrap()
                .is_some()
        );
        assert!(
            follower
                .present(&c, origin + 9610, 48_000)
                .unwrap()
                .is_none()
        );
    }
}

fn activate_audible_fixture(
    c: &mut ProjectController,
    root: &std::path::Path,
) -> synvelis_player::HeadlessDriver {
    use ruviform_audio_core::{AudioFormat, ChannelLayout, SampleFormat, SampleRate};
    use ruviform_media_reader::PrefetchConfig;
    use synvelis_player::{
        HeadlessDriver, ImportRequest,
        fixture::write_fixture,
        import::import_local,
        lowering::{EngineConfig, lower},
        resolver::prepare,
    };
    use synvelis_project::{
        ClipExtent, ClipPlacement, ClipPlayback, Command, MediaDuration, MediaTimeValue,
        PlaybackMapping, ProjectOp, SourceFrame, SourceRange, TimeAnchor,
    };
    let wav = root.join("audio.wav");
    write_fixture(&wav, 2, 48_000, 32).unwrap();
    let media = root.join("media");
    let source_id = import_local(
        c,
        &ImportRequest {
            path: wav,
            staging_root: root.join("staging"),
            media_root: media.clone(),
            resume: None,
        },
    )
    .unwrap()
    .commit
    .source_id;
    let apply = |c: &mut ProjectController, op| {
        c.apply(Command {
            expected_revision: c.live_revision(),
            op,
        })
        .unwrap();
    };
    apply(
        c,
        ProjectOp::AddTrack {
            name: "audio".into(),
        },
    );
    let track_id = *c.live().tracks.keys().next().unwrap();
    apply(c, ProjectOp::AddLane { track_id });
    let lane_id = *c.live().lanes.keys().next().unwrap();
    apply(
        c,
        ProjectOp::AddClip {
            lane_id,
            source_id,
            placement: ClipPlacement {
                anchor: TimeAnchor::Absolute(MediaTimeValue::new(0, 1, 48_000).unwrap()),
                extent: ClipExtent::Absolute(MediaDuration::new(32, 1, 48_000).unwrap()),
            },
            playback: ClipPlayback {
                mapping: PlaybackMapping::Natural,
                source_region: SourceRange::try_new(
                    SourceFrame::new(0).unwrap(),
                    SourceFrame::new(32).unwrap(),
                )
                .unwrap(),
            },
        },
    );
    let cfg = EngineConfig {
        sample_rate: 48_000,
        channels: 2,
        block_frames: 8,
    };
    let format = AudioFormat {
        sample_rate: SampleRate::new(48_000).unwrap(),
        layout: ChannelLayout::Stereo,
        sample_format: SampleFormat::F32,
    };
    let lowered = lower(c.live(), &|_| Some(format), &cfg);
    assert_eq!(lowered.playbacks.len(), 1);
    let source = prepare(
        c.live(),
        source_id,
        &media,
        &PrefetchConfig {
            block_frames: 8,
            block_count: 8,
            channels: 2,
            sample_rate: 48_000,
        },
    )
    .unwrap();
    let mut driver = HeadlessDriver::new(cfg);
    driver.activate(&lowered, vec![source]).unwrap();

    driver
}

#[test]
fn audio_pcm_progresses_while_video_work_is_parked_then_fails_with_unsupported_codec() {
    use std::{cell::Cell, fs, sync::mpsc, thread, time::Duration};

    use synvelis_player::{PumpPolicy, fixture::fixture_sample_f32};

    let input = video_avi(1, 25, 4, 40_000, *b"XXXX");
    let mut c = session(&input, 0, false);
    let root = synvelis_test_support::test_tmp_dir().join(format!(
        "synvelis-picture-audio-isolation-{}",
        std::process::id()
    ));
    fs::create_dir(&root).unwrap();
    let mut driver = activate_audible_fixture(&mut c, &root);
    let c_before = c.live().clone();
    let follower = PictureFollower::bind(&c).unwrap();
    let request = follower.request(&c, 4800, 48_000).unwrap().unwrap();

    let (started, observed) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let audio = thread::scope(|scope| {
        let decode = scope.spawn(move || {
            let first = Cell::new(true);
            // Pause the real worker's first cancellation poll. A handshake,
            // not a sleep or performance measurement, orders the audio run.
            request
                .decode_avi(input, 64, &|| {
                    if first.replace(false) {
                        started.send(()).unwrap();
                        gate.recv_timeout(Duration::from_secs(10)).unwrap();
                    }
                    false
                })
                .err()
        });
        observed.recv_timeout(Duration::from_secs(10)).unwrap();
        let played = driver.run(4, PumpPolicy::Every(1));
        release.send(()).unwrap();
        assert_eq!(decode.join().unwrap(), Some(PictureError::UnsupportedCodec));
        played.unwrap()
    });
    assert_eq!(audio.pcm.len(), 2);
    for (ch, plane) in audio.pcm.iter().enumerate() {
        assert_eq!(plane.len(), 32);
        for (frame, sample) in plane.iter().enumerate() {
            assert_eq!(sample.to_bits(), fixture_sample_f32(ch, frame).to_bits());
        }
    }
    assert_eq!(c.live(), &c_before);
    assert_eq!(follower.buffered(), 0);
    assert!(follower.present(&c, 4800, 48_000).unwrap().is_none());
    drop(driver);
    fs::remove_dir_all(&root).unwrap();
}

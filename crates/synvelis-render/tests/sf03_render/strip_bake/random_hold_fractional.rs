//! Raw `RandomHoldV1` on a fractional authored/device frame ratio.
use super::*;

// The fixed published Shared/epoch-zero V1 vectors for seed zero,
// independently used by the existing project and processor oracles.
const CELL_BITS: [u64; 2] = [0x3fd4_50b3_9b93_839e, 0x3fd3_56f9_4c0a_ce30];

fn fixture(root: &Path) -> ProjectController {
    let mut c = controller();
    let source = import_stereo(&mut c, root, 128);
    let selected_lane = lane(&mut c);
    let foreign_lane = lane(&mut c);
    add_clip(&mut c, selected_lane, source, 0, 21);
    add_clip(&mut c, foreign_lane, source, 16, 48);
    let selected = c
        .live()
        .routing
        .strip_of_track(c.live().lanes[&selected_lane].track_id)
        .unwrap()
        .id;
    let fader = c
        .live()
        .control
        .targets
        .values()
        .find(|t| t.owner == ControlOwner::Strip(selected) && t.role == ParameterRole::Fader)
        .unwrap()
        .id;
    apply(
        &mut c,
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.5,
        },
    );
    apply(
        &mut c,
        ProjectOp::SetStripPan {
            strip_id: selected,
            pan: 0.5,
        },
    );
    let pan = c
        .live()
        .control
        .targets
        .values()
        .find(|t| t.owner == ControlOwner::Strip(selected) && t.role == ParameterRole::Pan)
        .unwrap()
        .id;
    apply(
        &mut c,
        ProjectOp::AddModulationSource {
            owner: ControlOwner::Project,
            kind: SourceKind::RandomHoldV1 {
                seed: 0,
                hold_frames: 7_u64.try_into().unwrap(),
                frames_per_second: 32_000_u32.try_into().unwrap(),
            },
        },
    );
    let hold = *c.live().control.sources.keys().next_back().unwrap();
    for target in [fader, pan] {
        apply(
            &mut c,
            ProjectOp::AddModulationAssignment {
                source: hold,
                target,
                depth: 0.25,
                depth_source: None,
                polarity: Polarity::Bipolar,
                transform: Transform::Identity,
                enabled: true,
            },
        );
    }
    c
}

#[allow(clippy::cast_possible_truncation)] // Independent normalized f64 gain to the strip's f32 PCM law.
fn assert_fractional_pcm(pcm: &[Vec<f32>], start: usize, len: usize) {
    assert_eq!(pcm.len(), 2);
    for (channel, plane) in pcm.iter().enumerate() {
        assert_eq!(plane.len(), len);
        for (offset, &sample) in plane.iter().enumerate() {
            let frame = start + offset;
            // The present engine is 48 kHz, the authored grid is 32 kHz,
            // and one cell is 7 ticks. The first boundary lies at engine
            // frame 10.5: frame 10 still belongs to cell 0, frame 11 to cell 1.
            // Neither the product evaluator nor wall-clock/beat conversion
            // is used to select the literal value.
            let selected = if frame < 21 {
                let authored_tick = frame * 2 / 3;
                let cell = authored_tick / 7;
                let gain = 0.5 + 0.25 * f64::from_bits(CELL_BITS[cell]);
                let angle = (gain * std::f64::consts::FRAC_PI_2) as f32;
                let pan = if channel == 0 {
                    angle.cos()
                } else {
                    angle.sin()
                };
                fixture_sample_f32(channel, frame) * (gain as f32 * pan)
            } else {
                0.0
            };
            // Independent untouched second track: first overlaps the
            // modulated clip, then plays by itself at unity.
            let foreign = if (16..48).contains(&frame) {
                fixture_sample_f32(channel, frame - 16)
            } else {
                0.0
            };
            let expected = if frame < 16 {
                selected
            } else if frame < 21 {
                selected + foreign
            } else {
                foreign
            };
            assert_eq!(
                sample.to_bits(),
                expected.to_bits(),
                "fractional hold {frame}/{channel}"
            );
        }
    }
}

#[test]
fn authored_fractional_hold_raw_strip_live_wav_seek_and_reopen_are_absolute() {
    let root = scratch("raw-fractional-hold");
    let mut c = fixture(&root);
    let before = c.live().clone();

    let whole = rt_pcm(&c, &root, 48, 0, 1);
    let split = rt_pcm(&c, &root, 8, 0, 6);
    let wav = wav_pcm(&c, &root, "fractional-raw.wav", 0, 48, 8);
    for pcm in [&whole, &split, &wav] {
        assert_fractional_pcm(pcm, 0, 48);
    }
    assert_eq!(whole, split);
    assert_eq!(whole, wav);

    // A non-zero seek starts two frames before the fractional edge.
    // The callback-sized and offline/preroll paths must select the same
    // absolute cell instead of restarting, rounding or counting callbacks.
    let seek = rt_pcm(&c, &root, 8, 9, 4);
    let seek_wav = wav_pcm(&c, &root, "fractional-seek.wav", 9, 41, 7);
    assert_fractional_pcm(&seek, 9, 32);
    assert_fractional_pcm(&seek_wav, 9, 32);
    assert_eq!(seek, seek_wav);
    for (plane, entire) in seek.iter().zip(&whole) {
        assert_eq!(plane.as_slice(), &entire[9..41]);
    }

    assert_eq!(c.live(), &before);
    let bundle = root.join("bundle");
    let mut store = synvelis_project::DirectoryBundleStore::create(&bundle).unwrap();
    c.save(&mut store).unwrap();
    drop(store);
    let store = synvelis_project::DirectoryBundleStore::open_existing(bundle).unwrap();
    let mut reopened = controller();
    reopened.load(&store).unwrap();
    assert_eq!(reopened.live(), &before);
    let replay = rt_pcm(&reopened, &root, 8, 9, 4);
    let replay_wav = wav_pcm(&reopened, &root, "fractional-reopened.wav", 9, 41, 11);
    assert_fractional_pcm(&replay, 9, 32);
    assert_fractional_pcm(&replay_wav, 9, 32);
    assert_eq!(replay, seek);
    assert_eq!(replay_wav, seek);
    drop(store);
    fs::remove_dir_all(root).unwrap();
}

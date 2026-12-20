//! Compare structural-only and full PCM verification across decode blocks.

use ruviform_audio::render::OutputFacts;
use ruviform_audio_core::{ChannelLayout, SampleRate};
use ruviform_io_file::StagedFile;
use std::io::Write;
use synvelis_player::fixture::{fixture_sample_f32, wav_pcm16};
use synvelis_render::verify::reopen_check;

#[test]
fn sealed_readback_keeps_geometry_and_checks_the_last_frame() {
    for channels in [1_u16, 2] {
        for frames in [8191_usize, 8192, 8193, 65537] {
            let dest = synvelis_test_support::test_tmp_dir().join(format!(
                "sv-verify-{}-{channels}-{frames}.wav",
                std::process::id()
            ));
            let mut file = StagedFile::create(&dest).unwrap();
            file.write_all(&wav_pcm16(channels, 48_000, frames))
                .unwrap();
            let mut sealed = file.seal();
            let count = u64::try_from(frames).unwrap();
            let facts = OutputFacts {
                sample_rate: SampleRate::new(48_000).unwrap(),
                layout: if channels == 1 {
                    ChannelLayout::Mono
                } else {
                    ChannelLayout::Stereo
                },
                frames_emitted: count,
                range_start: 0,
                range_end_with_tail: count,
            };
            let plain = reopen_check(&mut sealed, &facts, None).unwrap();
            assert!(plain.reopened && !plain.pcm_checked);
            assert_eq!(
                (plain.channels, plain.sample_rate, plain.frames),
                (usize::from(channels), 48_000, count)
            );

            let compare = |planes: &[Vec<f32>]| {
                planes.len() == usize::from(channels)
                    && planes.iter().enumerate().all(|(ch, plane)| {
                        plane.len() == frames
                            && plane
                                .iter()
                                .enumerate()
                                .all(|(n, x)| x.to_bits() == fixture_sample_f32(ch, n).to_bits())
                    })
            };
            let checked = reopen_check(&mut sealed, &facts, Some(&compare)).unwrap();
            assert!(checked.reopened && checked.pcm_checked);
            assert_eq!(checked.frames, count);
            assert!(reopen_check(&mut sealed, &facts, Some(&|_| false)).is_err());
            for declared in [count - 1, count + 1] {
                let wrong = OutputFacts {
                    frames_emitted: declared,
                    range_end_with_tail: declared,
                    ..facts.clone()
                };
                assert!(reopen_check(&mut sealed, &wrong, None).is_err());
            }
        }
    }
}

#[test]
fn last_frame_loss_rejects_without_replacing_destination() {
    let dest = synvelis_test_support::test_tmp_dir()
        .join(format!("sv-verify-{}-short.wav", std::process::id()));
    let mut old = std::fs::File::create_new(&dest).unwrap();
    old.write_all(b"keep old export").unwrap();
    drop(old);
    {
        let mut file = StagedFile::create(&dest).unwrap();
        let wav = wav_pcm16(2, 48_000, 8193);
        file.write_all(&wav[..wav.len() - 4]).unwrap();
        let mut sealed = file.seal();
        let facts = OutputFacts {
            sample_rate: SampleRate::new(48_000).unwrap(),
            layout: ChannelLayout::Stereo,
            frames_emitted: 8193,
            range_start: 0,
            range_end_with_tail: 8193,
        };
        assert!(reopen_check(&mut sealed, &facts, None).is_err());
        assert!(reopen_check(&mut sealed, &facts, Some(&|_| true)).is_err());
    }
    assert_eq!(std::fs::read(&dest).unwrap(), b"keep old export");
    std::fs::remove_file(dest).unwrap();
}

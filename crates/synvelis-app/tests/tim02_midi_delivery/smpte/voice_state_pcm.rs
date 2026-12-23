//! Actual stereo samples returned by the app. Expected values are literal
//! fixture PCM, not read from the recorded events or the SDK state ledger.
use super::*;
use synvelis_player::driver::PlayReport;

fn fixture_bytes() -> Vec<u8> {
    format_zero(&[
        ev(0, &[0xc2, 12]),
        ev(0, &[0xd2, 8]),
        ev(1, &note_on(2, 61, 90)),
        ev(1, &[0xa2, 61, 16]),
        ev(2, &[0xb2, 64, 127]),
        ev(6, &note_off(2, 61, 0)),
        ev(8, &[0xb2, 64, 0]),
        ev(2, &[0xc2, 48]),
        ev(0, &[0xd2, 88]),
        ev(1, &note_on(2, 61, 100)),
        ev(1, &[0xa2, 61, 7]),
        ev(5, &note_off(2, 61, 0)),
        ev(1, &eot()),
    ])
}

fn expected(position: usize) -> [f32; 2] {
    // Clip starts at frame 120; SMPTE 25 × 40 ticks/s yields 48 samples/tick.
    match position {
        168..216 | 600..984 => [0.296_875, 0.156_25], // attack, later held by pedal alone
        216..600 => [0.296_875, 0.171_875],           // key pressure 16
        1128..1176 => [0.4375, 0.468_75],             // second program/pressure
        1176..1416 => [0.4375, 0.475_585_94],         // key pressure 7
        _ => [0.0; 2],
    }
}

fn compare(report: &PlayReport, positions: impl Iterator<Item = usize>, frames: usize) {
    assert_eq!(report.pcm.len(), 2);
    assert_eq!((report.pcm[0].len(), report.pcm[1].len()), (frames, frames));
    for (i, position) in positions.take(frames).enumerate() {
        let output = [report.pcm[0][i], report.pcm[1][i]];
        assert_eq!(
            output.map(f32::to_bits),
            expected(position).map(f32::to_bits),
            "output sample {i}, project frame {position}"
        );
    }
}

fn seek(f: &Fixture, proc: ProcessorId, frame: u32) {
    control(
        f,
        proc,
        TransportApplicationCommand::Seek(BeatPoint::new(i64::from(frame), 24_000).unwrap()),
    );
}

#[test]
fn saved_smpte_voice_reconstruction_reaches_master_pcm_on_seek_loop_and_stop() {
    let (f, proc) = opened("smpte-voice-master-pcm", &fixture_bytes());
    apply_play(&f, proc);
    compare(&f.engine.run(8, PumpPolicy::Every(1)).unwrap(), 0.., 2048);
    // The receiver now holds the later program/pressure. A silent/no-op chase
    // cannot pass either rewind, and a duplicate key will outlive pedal up.
    for start in [300_u32, 720] {
        seek(&f, proc, start);
        compare(
            &f.engine.run(1, PumpPolicy::Every(1)).unwrap(),
            usize::try_from(start).unwrap()..,
            256,
        );
    }
    control(
        &f,
        proc,
        TransportApplicationCommand::SetLoop {
            start: BeatPoint::new(720, 24_000).unwrap(),
            end: BeatPoint::new(1232, 24_000).unwrap(),
        },
    );
    f.engine.run(1, PumpPolicy::Every(1)).unwrap();
    seek(&f, proc, 720);
    compare(
        &f.engine.run(6, PumpPolicy::Every(1)).unwrap(),
        (720..1232).cycle(),
        1536,
    );
    control(&f, proc, TransportApplicationCommand::ClearLoop);
    f.engine.run(1, PumpPolicy::Every(1)).unwrap();
    seek(&f, proc, 720);
    compare(&f.engine.run(1, PumpPolicy::Every(1)).unwrap(), 720.., 256);
    control(&f, proc, TransportApplicationCommand::Stop);
    compare(
        &f.engine.run(2, PumpPolicy::Every(1)).unwrap(),
        std::iter::repeat(0),
        512,
    );
}

//! #1688: real verified PCM, semantic Player, natural prefetch exhaustion
//! during a running transport and position-true recovery without a seek.
use super::*;
use synvelis_player::{PlayReport, fixture::fixture_sample_f32};

const OFFSET: usize = 13;

fn assert_pcm_prefix(report: &PlayReport, engine_start: usize, frames: usize, prefix: usize) {
    assert_eq!(report.frames, frames as u64);
    assert_eq!(report.pcm.len(), 2);
    assert!(prefix <= frames);
    for (channel, plane) in report.pcm.iter().enumerate() {
        assert_eq!(plane.len(), frames);
        for (offset, sample) in plane.iter().copied().enumerate() {
            let expected = if offset < prefix {
                fixture_sample_f32(channel, OFFSET + engine_start + offset)
            } else {
                0.0
            };
            assert_eq!(
                sample,
                expected,
                "channel {channel}, engine frame {}",
                engine_start + offset
            );
        }
    }
}

#[test]
fn semantic_prefetch_exhaustion_keeps_clock_and_recovers_at_current_frame() {
    let root = scratch("ex014-prefetch-recovery");
    let mut c = controller();
    let source = import_stereo(&mut c, &root, "source.wav", 8192)
        .commit
        .source_id;
    let (_, lane) = add_track_strip(&mut c);
    add_clip(
        &mut c,
        lane,
        source,
        0,
        7168,
        i64::try_from(OFFSET).unwrap(),
    );
    let before = c.live().clone();
    let revision = c.live_revision();

    let mut runtime = new_engine();
    let plan = runtime
        .prepare(
            &request(1, revision),
            c.live(),
            revision,
            deps_for(c.live(), &root.join("media")),
        )
        .unwrap()
        .expect_built();
    runtime.publish(plan, c.live(), revision).unwrap();
    let block = engine().block_frames;

    // A real callback after successful publish, not an unstarted
    // consumer. Only the normal bounded producer supplies the data.
    let initial = runtime.run(1, PumpPolicy::Every(1)).unwrap();
    assert_pcm_prefix(&initial, 0, block, block);
    assert_eq!(runtime.cursor(), block as u64);
    let generation = runtime.rt_status().active_generation;
    assert!(generation > 0);
    assert_eq!(runtime.stats().len(), 1);
    let initial_stats = runtime.stats()[0].1.snapshot();
    assert_eq!(initial_stats.underrun, 0);
    assert_eq!(initial_stats.faulted, 0);
    assert_eq!(initial_stats.eof_blocks, 0);

    // No seeks, no changes to the source or Project, no producer pumps.
    // The finite ring must drain while the absolute engine cursor moves.
    let starve_blocks = prefetch().block_count + 2;
    let starve_frames = starve_blocks * block;
    let starved = runtime.run(starve_blocks, PumpPolicy::Every(0)).unwrap();
    let starved_stats = runtime.stats()[0].1.snapshot();
    let written = usize::try_from(starved_stats.written - initial_stats.written).unwrap();
    assert!(written > 0, "the warmed ring must contain real samples");
    assert!(written <= prefetch().block_count * block);
    assert!(written < starve_frames, "the ring must actually run out");
    assert_pcm_prefix(&starved, block, starve_frames, written);
    assert!(starved_stats.underrun > initial_stats.underrun);
    assert!(starved_stats.mismatch > initial_stats.mismatch);
    assert_eq!(starved_stats.faulted, 0);
    assert_eq!(starved_stats.eof_blocks, 0);
    assert_eq!(runtime.cursor(), (block + starve_frames) as u64);
    assert_eq!(runtime.rt_status().active_generation, generation);

    // Supply resumes; stale source frames are discarded, not replayed
    // at the advanced transport cursor. Compare every actual channel/frame
    // against the immutable fixture's original source time.
    let resume_at = block + starve_frames;
    let recovered = runtime.run(2, PumpPolicy::Every(1)).unwrap();
    assert_pcm_prefix(&recovered, resume_at, block * 2, block * 2);
    let recovered_stats = runtime.stats()[0].1.snapshot();
    assert!(recovered_stats.written >= starved_stats.written + (block * 2) as u64);
    assert_eq!(recovered_stats.underrun, starved_stats.underrun);
    assert!(recovered_stats.mismatch > starved_stats.mismatch);
    assert_eq!(recovered_stats.faulted, 0);
    assert_eq!(recovered_stats.eof_blocks, 0);
    assert_eq!(runtime.cursor(), (resume_at + block * 2) as u64);
    assert_eq!(runtime.rt_status().active_generation, generation);
    assert_eq!(c.live_revision(), revision);
    assert_eq!(c.live(), &before);
}

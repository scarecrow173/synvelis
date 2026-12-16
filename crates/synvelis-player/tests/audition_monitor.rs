//! The actual monitor samples, not just a request or a computed number.
use ruviform_audio_core::{ChannelLayout, SampleRate};
use synvelis_player::{MonitorRunReport, monitor_engine::audition::MatchedAudition};
use synvelis_project::{
    BranchId, ContentDigest, ProjectRevision, VariantSetId,
    variant::{
        BranchRevision, BranchRevisionRef, CompareSide, SignalAlignment,
        match_audition::{MatchKey, MonitorPcm, MonitorWindow},
    },
};

fn fixture() -> MatchKey {
    MatchKey {
        blind: true,
        branches: [1_u8, 2].map(|n| BranchRevisionRef {
            variant_set: VariantSetId::new(7),
            branch: BranchId::new(u128::from(n)),
            revision: BranchRevision(1),
            content_digest: ContentDigest::sha256(&[n]),
        }),
        revision: ProjectRevision(1),
        window: MonitorWindow {
            start: Some(17),
            frames: 96_000,
            rate: SampleRate::new(48_000).unwrap(),
            layout: ChannelLayout::Stereo,
        },
    }
}

fn report(frames: usize) -> MonitorRunReport {
    MonitorRunReport {
        playback: vec![vec![0.75; frames]; 2],
        monitor: vec![vec![0.5; frames]; 2],
        frames: frames as u64,
    }
}

#[test]
fn measured_receipt_is_published_only_after_real_monitor_attenuation() {
    let k = fixture();
    let a: Vec<_> = (0..96_000)
        .map(|i| 0.125 * (std::f64::consts::TAU * f64::from(i) / 48.0).sin())
        .collect();
    let b: Vec<_> = a.iter().map(|v| v * 0.5).collect();
    let mut monitor = MatchedAudition::default();
    let prepare = |monitor: &mut MatchedAudition| {
        let request = monitor.request(k.clone(), CompareSide::Left);
        request
            .measure(
                &[
                    MonitorPcm {
                        branch: &k.branches[0],
                        revision: k.revision,
                        window: k.window,
                        channels: &[&a, &a],
                    },
                    MonitorPcm {
                        branch: &k.branches[1],
                        revision: k.revision,
                        window: k.window,
                        channels: &[&b, &b],
                    },
                ],
                SignalAlignment::Aligned,
                257,
            )
            .unwrap()
    };
    let prepared = prepare(&mut monitor);
    let mut left = report(64);
    assert!(monitor.pending());
    assert!(monitor.reveal(true).is_none());
    assert!(!monitor.apply(prepared, &k, CompareSide::Right, 17, &mut left));
    assert_eq!(left.monitor, report(64).monitor);
    let fresh = prepare(&mut monitor);
    assert!(monitor.apply(fresh, &k, CompareSide::Left, 17, &mut left));
    assert!(!monitor.pending());
    assert!(monitor.reveal(false).is_none());
    assert!(monitor.reveal(true).is_some());
    assert_eq!(left.playback, report(64).playback);
    assert!(left.monitor[0][0] < 0.5 && left.monitor[0][0] > 0.49);
    assert!((left.monitor[0][63] - 0.375).abs() < 1e-6);
    let mut next = report(192);
    assert!(!monitor.next_block(&k, CompareSide::Left, 17, &mut next));
    assert_eq!(next.monitor, report(192).monitor);
    assert!(monitor.next_block(&k, CompareSide::Left, 81, &mut next));
    assert!(
        next.monitor[1][63..]
            .iter()
            .all(|v| (*v - 0.25).abs() < 1e-6)
    );
    assert_eq!(next.playback, report(192).playback);
    monitor.stop();
    assert!(!monitor.next_block(&k, CompareSide::Left, 273, &mut next));
    assert!(monitor.reveal(true).is_none());
}

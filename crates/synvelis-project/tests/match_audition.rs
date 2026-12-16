//! Linux reference: external libebur128 1.2.6 fixture from #1036.
//! No physical audio device or native GUI acceptance is implied.
use ruviform_audio_core::{ChannelLayout, SampleRate};
use synvelis_project::{
    BranchId, ContentDigest, ProjectRevision, VariantSetId,
    variant::{
        BranchRevision, BranchRevisionRef, CompareSide, SignalAlignment,
        match_audition::{
            AuditionMonitor, MatchKey, MatchRequest, MatchUnavailable, MonitorPcm, MonitorWindow,
            PreparedMatch,
        },
    },
};

fn key() -> MatchKey {
    MatchKey {
        blind: false,
        branches: [1_u8, 2].map(|n| BranchRevisionRef {
            variant_set: VariantSetId::new(7),
            branch: BranchId::new(u128::from(n)),
            revision: BranchRevision(1),
            content_digest: ContentDigest::sha256(&[n]),
        }),
        revision: ProjectRevision(1),
        window: MonitorWindow {
            start: Some(1024),
            frames: 96_000,
            rate: SampleRate::new(48_000).unwrap(),
            layout: ChannelLayout::Stereo,
        },
    }
}
fn tone(amplitude: f64) -> Vec<f64> {
    (0..96_000)
        .map(|i| amplitude * (std::f64::consts::TAU * 1000.0 * f64::from(i) / 48_000.0).sin())
        .collect()
}
fn measure(
    req: MatchRequest,
    a: &[f64],
    b: &[f64],
    left: &MatchKey,
    right: &MatchKey,
    chunk: usize,
) -> Result<PreparedMatch, MatchUnavailable> {
    req.measure(
        &[
            MonitorPcm {
                branch: &left.branches[0],
                revision: left.revision,
                window: left.window,
                channels: &[a, a],
            },
            MonitorPcm {
                branch: &right.branches[1],
                revision: right.revision,
                window: right.window,
                channels: &[b, b],
            },
        ],
        SignalAlignment::Aligned,
        chunk,
    )
}
#[test]
fn stereo_reference_is_partition_independent_and_monitor_only() {
    let k = key();
    let (a, b) = (tone(0.125), tone(0.0625));
    let mut monitor = AuditionMonitor::default();
    let mut reference: Option<[f64; 2]> = None;
    for chunk in [96_000, 257] {
        let req = monitor.request(k.clone(), CompareSide::Left);
        let p = measure(req, &a, &b, &k, &k, chunk).unwrap();
        assert!(monitor.apply(p, &k, |side, gain| side == CompareSide::Left
            && (gain + 6.0206).abs() < 0.05));
        assert!(monitor.reveal(true, false).is_none());
        let (_, proof) = monitor.reveal(true, true).unwrap();
        assert_eq!(proof.accepted_blocks, [17, 17]);
        assert!((proof.lufs[0] + 18.055_112_973_2).abs() < 0.05);
        assert!((proof.lufs[1] + 24.075_712_886_5).abs() < 0.05);
        assert_eq!(proof.gain_db[1].to_bits(), 0.0_f64.to_bits());
        assert!(proof.gain_db.iter().all(|gain| *gain <= 0.));
        if let Some(levels) = reference.replace(proof.lufs) {
            assert_eq!(levels.map(f64::to_bits), proof.lufs.map(f64::to_bits));
        }
    }
    assert_eq!(tone(0.125), a);
    assert_eq!(tone(0.0625), b);
}
#[test]
fn missing_signal_and_mismatched_window_are_not_zero_db_evidence() {
    let k = key();
    let a = tone(0.125);
    let mut monitor = AuditionMonitor::default();
    let req = monitor.request(k.clone(), CompareSide::Left);
    assert_eq!(
        measure(req, &tone(0.), &a, &k, &k, 257).err(),
        Some(MatchUnavailable::NoLoudness)
    );
    let mut other = k.clone();
    other.window.start = Some(1025);
    let req = monitor.request(k.clone(), CompareSide::Right);
    assert_eq!(
        measure(req, &a, &a, &k, &other, 257).err(),
        Some(MatchUnavailable::Unaligned)
    );
    let mut invalid = a.clone();
    invalid[47_888] = f64::NAN;
    let req = monitor.request(k.clone(), CompareSide::Left);
    assert_eq!(
        measure(req, &invalid, &a, &k, &k, 257).err(),
        Some(MatchUnavailable::Unsupported)
    );
    assert!(monitor.reveal(false, false).is_none());
}

#[test]
fn rejected_or_stale_callbacks_do_not_publish_over_an_active_audition() {
    let k = key();
    let a = tone(0.125);
    let mut monitor = AuditionMonitor::default();
    let run = |monitor: &mut AuditionMonitor, side| {
        measure(monitor.request(k.clone(), side), &a, &a, &k, &k, 257).unwrap()
    };
    let initial = run(&mut monitor, CompareSide::Left);
    assert!(monitor.apply(initial, &k, |_, gain| gain.abs() < f64::EPSILON));
    let old = run(&mut monitor, CompareSide::Right);
    monitor.cancel();
    let fresh = run(&mut monitor, CompareSide::Right);
    assert!(!monitor.apply(old, &k, |_, _| panic!("retired work")));
    assert_eq!(monitor.requested(), Some(CompareSide::Right));
    assert!(!monitor.apply(fresh, &k, |_, _| false));
    assert_eq!(monitor.reveal(false, false).unwrap().0, CompareSide::Left);
    let stale = run(&mut monitor, CompareSide::Right);
    let mut changed = k.clone();
    changed.branches[1].revision = BranchRevision(2);
    assert!(!monitor.apply(stale, &changed, |_, _| panic!("stale revision")));
    let interrupted = run(&mut monitor, CompareSide::Right);
    monitor.stop();
    assert!(!monitor.apply(interrupted, &k, |_, _| panic!("stopped")));
    assert!(monitor.reveal(false, false).is_none());
}

#[test]
fn blind_mode_is_bound_to_the_request_not_a_late_display_hint() {
    let mut k = key();
    k.blind = true;
    let mut monitor = AuditionMonitor::default();
    let request = monitor.request(k.clone(), CompareSide::Right);
    assert!(monitor.pending());
    assert_eq!(monitor.requested(), None);
    let a = tone(0.125);
    let prepared = measure(request, &a, &a, &k, &k, 257).unwrap();
    assert!(monitor.apply(prepared, &k, |_, _| true));
    assert!(!monitor.pending());
    assert!(monitor.reveal(false, false).is_none());
    assert_eq!(monitor.reveal(false, true).unwrap().0, CompareSide::Right);
}

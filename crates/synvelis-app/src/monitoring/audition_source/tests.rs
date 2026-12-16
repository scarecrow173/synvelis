use super::*;
use ruviform_audio_core::SampleRate;
use synvelis_project::{BranchId, VariantSetId, variant::BranchRevision};

struct Fixture {
    context: Context,
    key: MatchKey,
    a: Vec<f32>,
    b: Vec<f32>,
}

impl Fixture {
    fn new() -> Self {
        let rate = SampleRate::new(48_000).unwrap();
        let context = Context {
            project: ProjectId::new(3),
            revision: ProjectRevision(7),
            clock: ClockEpochId::new(4),
            format: AudioFormat {
                sample_rate: rate,
                layout: ChannelLayout::Stereo,
                sample_format: SampleFormat::F32,
            },
        };
        let key = MatchKey {
            blind: true,
            branches: [1_u8, 2].map(|n| BranchRevisionRef {
                variant_set: VariantSetId::new(5),
                branch: BranchId::new(u128::from(n)),
                revision: BranchRevision(1),
                content_digest: ContentDigest::sha256(&[n]),
            }),
            revision: context.revision,
            window: MonitorWindow {
                start: Some(128),
                frames: 96_000,
                rate,
                layout: ChannelLayout::Stereo,
            },
        };
        let a: Vec<_> = (0..96_000)
            .map(|frame| {
                0.125
                    * (std::f32::consts::TAU * f32::from(u8::try_from(frame % 48).unwrap()) / 48.0)
                        .sin()
            })
            .collect();
        let b = a.iter().map(|sample| 0.5 * sample).collect();
        Self { context, key, a, b }
    }

    fn sources(&self) -> [TrustedAuditionPcm<'_>; 2] {
        std::array::from_fn(|ix| {
            let sample = if ix == 0 { &self.a[..] } else { &self.b[..] };
            let stereo = [sample; 2];
            TrustedAuditionPcm {
                project: self.context.project,
                branch: &self.key.branches[ix],
                revision: self.context.revision,
                clock: self.context.clock,
                window: self.key.window,
                render: ContentDigest::sha256(if ix == 0 {
                    b"render-left"
                } else {
                    b"render-right"
                }),
                pcm_sha256: canonical_audition_pcm_sha256(self.key.window, stereo).unwrap(),
                stereo,
            }
        })
    }

    fn prepare(
        &self,
        sides: &[TrustedAuditionPcm<'_>; 2],
        side: CompareSide,
    ) -> Result<PreparedAuditionSource, AuditionSourceRefusal> {
        prepare_source(
            self.context,
            self.key.clone(),
            sides,
            side,
            SignalAlignment::Aligned,
        )
    }
}

#[test]
fn prepared_ab_source_matches_after_ramp_without_changing_raw_pcm() {
    let f = Fixture::new();
    let sources = f.sources();
    let originals = [f.a.clone(), f.b.clone()];
    let a = f.prepare(&sources, CompareSide::Left).unwrap();
    let b = f.prepare(&sources, CompareSide::Right).unwrap();
    assert_eq!((a.window(), b.window()), (f.key.window, f.key.window));
    for (left, right) in a.monitor_planes().into_iter().zip(b.monitor_planes()) {
        assert_eq!(right, &originals[1]);
        assert!(left[1] < originals[0][1] && left[1] > originals[1][1]);
        for (x, y) in left[128..].iter().zip(&right[128..]) {
            assert!((x - y).abs() < 1.0e-5);
        }
    }
    for (actual, original) in [&f.a, &f.b].into_iter().zip(&originals) {
        assert_eq!(actual.len(), original.len());
        assert!(
            actual
                .iter()
                .zip(original)
                .all(|(a, b)| a.to_bits() == b.to_bits())
        );
    }
}

#[test]
fn matched_source_cannot_be_rebound_to_other_content_or_clock() {
    let f = Fixture::new();
    let sources = f.sources();
    let prepared = f.prepare(&sources, CompareSide::Right).unwrap();
    let renders = sources.each_ref().map(|source| source.render);
    let digests = sources.each_ref().map(|source| source.pcm_sha256);
    let current = |key: &MatchKey, clock, stamps| {
        prepared.matches_preparation(
            key,
            f.context.project,
            clock,
            f.context.format,
            stamps,
            digests,
        )
    };
    assert!(current(&f.key, f.context.clock, renders));
    let mut stale = f.key.clone();
    stale.revision.0 += 1;
    assert!(!current(&stale, f.context.clock, renders));
    assert!(!current(&f.key, ClockEpochId::new(9), renders));
    assert!(!current(&f.key, f.context.clock, [renders[1], renders[0]]));

    let mut swapped = f.sources();
    swapped[0].stereo = [&f.b, &f.b];
    assert_eq!(
        f.prepare(&swapped, CompareSide::Left).err(),
        Some(AuditionSourceRefusal::MaterialChanged)
    );
    let mut wrong_epoch = f.sources();
    wrong_epoch[1].clock = ClockEpochId::new(9);
    assert_eq!(
        f.prepare(&wrong_epoch, CompareSide::Left).err(),
        Some(AuditionSourceRefusal::Stale)
    );
}

#[test]
fn missing_alignment_invalid_shape_and_silence_are_not_prepared() {
    let f = Fixture::new();
    let mut sides = f.sources();
    let missing = prepare_source(
        f.context,
        f.key.clone(),
        &sides,
        CompareSide::Left,
        SignalAlignment::Unavailable,
    );
    assert_eq!(
        missing.err(),
        Some(AuditionSourceRefusal::Match(MatchUnavailable::Unaligned))
    );
    sides[1].stereo = [&f.b[..17], &f.b[..17]];
    assert_eq!(
        f.prepare(&sides, CompareSide::Left).err(),
        Some(AuditionSourceRefusal::UnsupportedWindow)
    );
    let silence = vec![0.0_f32; f.key.window.frames];
    sides[1].stereo = [&silence, &silence];
    sides[1].pcm_sha256 = canonical_audition_pcm_sha256(f.key.window, sides[1].stereo).unwrap();
    assert_eq!(
        f.prepare(&sides, CompareSide::Left).err(),
        Some(AuditionSourceRefusal::Match(MatchUnavailable::NoLoudness))
    );
}

#[test]
fn canonical_source_refuses_frame_overflow_budget_and_bad_samples() {
    let f = Fixture::new();
    for window in [
        MonitorWindow {
            start: None,
            ..f.key.window
        },
        MonitorWindow {
            start: Some(u64::MAX),
            ..f.key.window
        },
        MonitorWindow {
            frames: AUDITION_MAX_FRAMES + 1,
            ..f.key.window
        },
    ] {
        assert_eq!(
            canonical_audition_pcm_sha256(window, [&f.a, &f.b]),
            Err(AuditionSourceRefusal::UnsupportedWindow)
        );
    }
    let mut invalid = f.a.clone();
    invalid[0] = f32::NAN;
    assert_eq!(
        canonical_audition_pcm_sha256(f.key.window, [&invalid, &f.b]),
        Err(AuditionSourceRefusal::UnsupportedWindow)
    );
}

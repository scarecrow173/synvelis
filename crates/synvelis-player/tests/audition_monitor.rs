//! The actual monitor samples, not just a request or a computed number.
use ruviform_audio_core::{AudioFormat, ChannelLayout, SampleFormat, SampleRate};
use synvelis_player::{
    MonitorRoute, MonitorRtNodeConfig, MonitorRtSegment, MonitorRunReport,
    monitor_engine::audition::MatchedAudition,
    monitor_rt::output::{
        MonitorAuditionBasis, MonitorAuditionBlock, MonitorAuditionError, MonitorAuditionReceipt,
        MonitorOutputCallback, MonitorOutputControl, prepare_monitor_output,
    },
};
use synvelis_project::{
    BranchId, ContentDigest, ProjectRevision, VariantSetId,
    variant::{
        BranchRevision, BranchRevisionRef, CompareSide, SignalAlignment,
        match_audition::{MatchKey, MonitorPcm, MonitorWindow, PreparedMatch},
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

const MIX_FRAMES: usize = 128;
const TILE: u32 = 128;
const MASTER: [[f32; MIX_FRAMES]; 2] = [[0.875; MIX_FRAMES], [-0.75; MIX_FRAMES]];
const CAPTURE: [[f32; MIX_FRAMES]; 2] = [[0.375; MIX_FRAMES], [-0.5; MIX_FRAMES]];

struct OutputWitness {
    owner: MonitorOutputControl,
    callback: MonitorOutputCallback,
    master: [[f32; MIX_FRAMES]; 2],
    raw: [[f32; MIX_FRAMES]; 2],
    monitor: [[f32; MIX_FRAMES]; 2],
}

impl OutputWitness {
    fn new() -> Self {
        let (owner, callback) = prepare_monitor_output(MonitorRtNodeConfig {
            format: AudioFormat {
                sample_rate: SampleRate::new(48_000).unwrap(),
                sample_format: SampleFormat::F32,
                layout: ChannelLayout::Stereo,
            },
            max_block_frames: MIX_FRAMES,
            ramp_frames: 4,
            control_capacity: 1,
        })
        .unwrap();
        let mut out = Self {
            owner,
            callback,
            master: MASTER,
            raw: CAPTURE,
            monitor: [[f32::NAN; MIX_FRAMES]; 2],
        };
        // Establish unity playback before comparing the level-match envelope;
        // the independent route-switch envelope is not the measured gain.
        out.ordinary(0, MonitorRoute::Playback);
        out.assert_route_tail(&MASTER);
        out
    }

    fn ordinary(&mut self, sequence: u64, route: MonitorRoute) {
        self.owner
            .schedule()
            .push_tile(sequence, TILE, &[MonitorRtSegment::new(0, TILE, route)])
            .unwrap();
        self.ordinary_tick();
    }

    fn ordinary_tick(&mut self) {
        let [left, right] = &mut self.monitor;
        self.callback
            .process(
                &[&self.master[0], &self.master[1]],
                &[&self.raw[0], &self.raw[1]],
                &mut [left, right],
            )
            .unwrap();
    }

    fn assert_route_tail(&self, expected: &[[f32; MIX_FRAMES]; 2]) {
        for (channel, source) in self.monitor.iter().zip(expected) {
            assert!(
                channel[3..]
                    .iter()
                    .zip(&source[3..])
                    .all(|(a, b)| a.to_bits() == b.to_bits())
            );
        }
    }

    fn assert_silent(&self) {
        assert!(self.monitor.iter().flatten().all(|v| v.to_bits() == 0));
    }

    fn queue(
        &mut self,
        sequence: u64,
        report: &MonitorRunReport,
        selection: &MonitorAuditionBasis,
        transport: &MonitorAuditionBasis,
    ) -> MonitorAuditionBlock {
        let block = self
            .owner
            .queue_guarded_audition_block(
                sequence,
                [0, 1].map(|channel| Box::from(report.monitor[channel].as_slice())),
                [selection.permit(), transport.permit()],
            )
            .unwrap();
        assert_eq!(block.receipt(), None, "queued is not rendered");
        block
    }

    fn consume(
        &mut self,
        block: &MonitorAuditionBlock,
    ) -> Result<MonitorAuditionReceipt, MonitorAuditionError> {
        let [left, right] = &mut self.monitor;
        self.callback.process_audition(block, &mut [left, right])
    }

    fn copy(
        &mut self,
        sequence: u64,
        report: &MonitorRunReport,
        selection: &MonitorAuditionBasis,
        transport: &MonitorAuditionBasis,
    ) {
        let block = self.queue(sequence, report, selection, transport);
        let w = MonitorAuditionReceipt {
            sequence,
            frames: MIX_FRAMES,
        };
        assert_eq!(self.consume(&block).unwrap(), w);
        assert_eq!(block.receipt(), Some(w));
        for (actual, prepared) in self.monitor.iter().zip(&report.monitor) {
            assert!(
                actual
                    .iter()
                    .zip(prepared)
                    .all(|(a, b)| a.to_bits() == b.to_bits())
            );
        }
    }
}

struct MeasuredTones {
    key: MatchKey,
    pcm: [Vec<f32>; 2],
    measurement: [Vec<f64>; 2],
}

impl MeasuredTones {
    fn new() -> Self {
        let loud = (0_u16..48)
            .map(|n| 0.125_f32 * (std::f32::consts::TAU * f32::from(n) / 48.0).sin())
            .collect::<Vec<_>>()
            .repeat(2_000);
        let quiet = loud.iter().map(|v| v * 0.5).collect();
        let pcm = [loud, quiet];
        let measurement = pcm
            .each_ref()
            .map(|p| p.iter().copied().map(f64::from).collect());
        Self {
            key: fixture(),
            pcm,
            measurement,
        }
    }

    fn prepare(&self, matcher: &mut MatchedAudition, side: CompareSide) -> PreparedMatch {
        let [a, b] = self.measurement.each_ref().map(Vec::as_slice);
        matcher
            .request(self.key.clone(), side)
            .measure(
                &[
                    MonitorPcm {
                        branch: &self.key.branches[0],
                        revision: self.key.revision,
                        window: self.key.window,
                        channels: &[a, a],
                    },
                    MonitorPcm {
                        branch: &self.key.branches[1],
                        revision: self.key.revision,
                        window: self.key.window,
                        channels: &[b, b],
                    },
                ],
                SignalAlignment::Aligned,
                257,
            )
            .unwrap()
    }

    fn plane(&self, side: CompareSide, offset: usize) -> &[f32] {
        let index = usize::from(side == CompareSide::Right);
        &self.pcm[index][offset..offset + MIX_FRAMES]
    }

    fn content_frame(&self, offset: u64) -> u64 {
        self.key.window.start.unwrap() + offset
    }
}

fn matched_report(raw: &[f32]) -> MonitorRunReport {
    MonitorRunReport {
        playback: MASTER.iter().map(|p| p.to_vec()).collect(),
        monitor: [raw.to_vec(), raw.to_vec()].into(),
        frames: u64::from(TILE),
    }
}

fn assert_measured_ramp(report: &MonitorRunReport, raw: &[f32], from: f64, to: f64) {
    for channel in &report.monitor {
        for (index, (&actual, &input)) in channel.iter().zip(raw).enumerate() {
            let position = f64::from(u32::try_from(index + 1).unwrap()) / f64::from(TILE);
            let expected = f64::from(input) * (from + (to - from) * position);
            assert!((f64::from(actual) - expected).abs() < 2e-7, "frame {index}");
        }
    }
    for (playback, original) in report.playback.iter().zip(&MASTER) {
        assert!(
            playback
                .iter()
                .zip(original)
                .all(|(a, b)| a.to_bits() == b.to_bits())
        );
    }
}

// This connects existing public Player APIs in a software-only oracle.
// Lifetime bases are test owners, not product selection/transport authority.
#[test]
fn measured_ab_reaches_only_the_guarded_monitor_copy() {
    let tones = MeasuredTones::new();
    let before = tones.pcm.clone();
    let mut matcher = MatchedAudition::default();
    let transport = MonitorAuditionBasis::default();
    let a = MonitorAuditionBasis::default();
    let b = MonitorAuditionBasis::default();
    let mut graph = OutputWitness::new();

    let mut steady_a: Option<[[f32; MIX_FRAMES]; 2]> = None;
    for (side, selection, seq, from, to) in [
        (CompareSide::Left, &a, 1, 1.0, 0.5),
        (CompareSide::Right, &b, 3, 0.5, 1.0),
    ] {
        let raw = tones.plane(side, 0);
        let mut first = matched_report(raw);
        let proof = tones.prepare(&mut matcher, side);
        assert!(matcher.pending());
        assert!(matcher.reveal(false).is_none());
        assert!(matcher.apply(proof, &tones.key, side, tones.content_frame(0), &mut first));
        assert_measured_ramp(&first, raw, from, to);

        let (observed_side, proof) = matcher.reveal(true).unwrap();
        assert_eq!(observed_side, side);
        assert_eq!(proof.key, tones.key);
        assert_eq!(proof.accepted_blocks, [17, 17]);
        assert!((proof.gain_db[0] - 20.0 * 0.5_f64.log10()).abs() < 1e-6);
        assert_eq!(proof.gain_db[1].to_bits(), 0.0_f64.to_bits());
        graph.copy(seq, &first, selection, &transport);
        assert!(matcher.reveal(false).is_none());

        let raw = tones.plane(side, MIX_FRAMES);
        let mut steady = matched_report(raw);
        assert!(matcher.next_block(
            &tones.key,
            side,
            tones.content_frame(u64::from(TILE)),
            &mut steady
        ));
        assert_measured_ramp(&steady, raw, to, to);
        graph.copy(seq + 1, &steady, selection, &transport);
        if let Some(prior) = steady_a {
            for (actual, matched_a) in graph
                .monitor
                .iter()
                .flatten()
                .zip(prior.into_iter().flatten())
            {
                assert!((*actual - matched_a).abs() < 2e-7);
            }
        } else {
            steady_a = Some(graph.monitor);
        }
    }

    let side = CompareSide::Right;
    let mut pending = matched_report(tones.plane(side, 2 * MIX_FRAMES));
    assert!(matcher.next_block(
        &tones.key,
        side,
        tones.content_frame(2 * u64::from(TILE)),
        &mut pending
    ));
    let retired = graph.queue(5, &pending, &b, &transport);
    drop(transport);
    assert!(matches!(
        graph.consume(&retired),
        Err(MonitorAuditionError::Expired)
    ));
    graph.assert_silent();
    assert_eq!(retired.receipt(), None);
    // The ordinary callback drains the retired tag without emitting its PCM.
    graph.ordinary_tick();
    graph.assert_silent();
    assert_eq!(retired.receipt(), None);
    graph.ordinary(6, MonitorRoute::Playback);
    graph.assert_route_tail(&MASTER);
    graph.ordinary(7, MonitorRoute::Input);
    graph.assert_route_tail(&CAPTURE);
    assert_eq!(
        graph.master.map(|p| p.map(f32::to_bits)),
        MASTER.map(|p| p.map(f32::to_bits))
    );
    assert_eq!(
        graph.raw.map(|p| p.map(f32::to_bits)),
        CAPTURE.map(|p| p.map(f32::to_bits))
    );
    for (after, before) in tones.pcm.iter().zip(&before) {
        assert!(
            after
                .iter()
                .zip(before)
                .all(|(a, b)| a.to_bits() == b.to_bits())
        );
    }
}

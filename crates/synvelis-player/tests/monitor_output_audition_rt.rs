//! Real monitor-graph scope/PCM oracle and isolated RT heap check.

use std::alloc::System;

use ruviform_audio_core::{AudioFormat, ChannelLayout, SampleFormat, SampleRate};
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};
use synvelis_player::{
    MonitorRoute, MonitorRtControlError, MonitorRtNodeConfig, MonitorRtSegment,
    monitor_rt::output::{
        MonitorAuditionError, MonitorAuditionReceipt, MonitorOutputCallback, MonitorOutputControl,
        MonitorOutputError, prepare_monitor_output,
    },
};

#[global_allocator]
static ALLOC: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

const FRAMES: usize = 32;
const MASTER: [[f32; FRAMES]; 2] = [[0.875; FRAMES], [-0.875; FRAMES]];
const RAW: [[f32; FRAMES]; 2] = [[0.75; FRAMES], [-0.75; FRAMES]];

fn fixture() -> (MonitorOutputControl, MonitorOutputCallback) {
    prepare_monitor_output(MonitorRtNodeConfig {
        format: AudioFormat {
            sample_rate: SampleRate::new(48_000).unwrap(),
            sample_format: SampleFormat::F32,
            layout: ChannelLayout::Stereo,
        },
        max_block_frames: FRAMES,
        ramp_frames: 4,
        control_capacity: 1,
    })
    .unwrap()
}

fn source(left: f32, right: f32) -> [Box<[f32]>; 2] {
    [Box::new([left; FRAMES]), Box::new([right; FRAMES])]
}

fn ordinary(
    owner: &mut MonitorOutputControl,
    sequence: u64,
    route: MonitorRoute,
) -> Result<(), MonitorRtControlError> {
    owner
        .schedule()
        .push_tile(sequence, 32, &[MonitorRtSegment::new(0, 32, route)])
}

struct Io {
    master: [[f32; FRAMES]; 2],
    raw: [[f32; FRAMES]; 2],
    monitor: [[f32; FRAMES]; 2],
}

impl Io {
    fn ports(&mut self) -> [&mut [f32]; 2] {
        let [left, right] = &mut self.monitor;
        [left, right]
    }

    fn tick(&mut self, callback: &mut MonitorOutputCallback) {
        let [left, right] = &mut self.monitor;
        callback
            .process(
                &[&self.master[0], &self.master[1]],
                &[&self.raw[0], &self.raw[1]],
                &mut [left, right],
            )
            .unwrap();
    }

    fn expect_sample(&self, index: usize, expected: [f32; 2]) {
        for (channel, sample) in self.monitor.iter().zip(expected) {
            assert_eq!(channel[index].to_bits(), sample.to_bits());
        }
    }

    fn expect_silence(&self) {
        assert!(self.monitor.iter().flatten().all(|s| s.to_bits() == 0));
    }

    fn sources_unchanged(&self) {
        for (inputs, expected) in [(&self.master, &MASTER), (&self.raw, &RAW)] {
            assert_eq!(
                inputs.map(|plane| plane.map(f32::to_bits)),
                expected.map(|plane| plane.map(f32::to_bits))
            );
        }
    }
}

fn no_heap<T>(callback: impl FnOnce() -> T) -> T {
    let region = Region::new(ALLOC);
    let value = callback();
    let stats = region.change();
    assert_eq!(stats.allocations, 0, "{stats:?}");
    assert_eq!(stats.reallocations, 0, "{stats:?}");
    assert_eq!(stats.deallocations, 0, "{stats:?}");
    value
}

fn receipt(sequence: u64) -> MonitorAuditionReceipt {
    MonitorAuditionReceipt {
        sequence,
        frames: FRAMES,
    }
}

fn switch(owner: &mut MonitorOutputControl, callback: &mut MonitorOutputCallback, io: &mut Io) {
    ordinary(owner, 0, MonitorRoute::Input).unwrap();
    assert!(matches!(
        owner.queue_audition_block(1, source(0.25, -0.25)),
        Err(MonitorAuditionError::Busy)
    ));
    io.tick(callback);
    io.expect_sample(FRAMES - 1, [0.75, -0.75]);

    let a = owner.queue_audition_block(1, source(0.25, -0.25)).unwrap();
    assert_eq!(a.receipt(), None);
    assert!(matches!(
        no_heap(|| callback.process_audition(&a, &mut [&mut [1.0; FRAMES]])),
        Err(MonitorAuditionError::Output(MonitorOutputError::Shape))
    ));
    assert_eq!(a.receipt(), None);
    assert_eq!(
        no_heap(|| callback.process_audition(&a, &mut io.ports())).unwrap(),
        receipt(1)
    );
    assert_eq!(a.receipt(), Some(receipt(1)));
    // Even during Input ramp-out, the callback has no raw capture PCM.
    io.expect_sample(0, [0.0625, -0.0625]);
    io.expect_sample(FRAMES - 1, [0.25, -0.25]);

    let b = owner
        .queue_audition_block(2, source(-0.375, 0.125))
        .unwrap();
    assert_eq!(b.receipt(), None);
    assert!(matches!(
        no_heap(|| callback.process_audition(&a, &mut io.ports())),
        Err(MonitorAuditionError::Expired)
    ));
    io.expect_silence();
    assert_eq!(
        no_heap(|| callback.process_audition(&b, &mut io.ports())).unwrap(),
        receipt(2)
    );
    io.expect_sample(0, [-0.375, 0.125]);
    io.expect_sample(FRAMES - 1, [-0.375, 0.125]);
    assert_eq!(b.receipt(), Some(receipt(2)));
    io.sources_unchanged();
}

fn cancel(owner: &mut MonitorOutputControl, callback: &mut MonitorOutputCallback, io: &mut Io) {
    let c = owner
        .queue_audition_block(u64::MAX - 1, source(0.5, 0.5))
        .unwrap();
    let (_other, mut wrong) = fixture();
    assert!(matches!(
        no_heap(|| wrong.process_audition(&c, &mut io.ports())),
        Err(MonitorAuditionError::Expired)
    ));
    io.expect_silence();
    owner.retire_audition();
    assert!(matches!(
        no_heap(|| callback.process_audition(&c, &mut io.ports())),
        Err(MonitorAuditionError::Expired)
    ));
    io.expect_silence();
    assert!(matches!(
        owner.queue_audition_block(4, source(0.25, 0.25)),
        Err(MonitorAuditionError::Busy)
    ));
    // An ordinary tick drains the retired far-ahead token as silence,
    // without letting its sequence reset normal transport.
    no_heap(|| io.tick(callback));
    io.expect_silence();
    assert_eq!(c.receipt(), None);

    ordinary(owner, 4, MonitorRoute::Playback).unwrap();
    no_heap(|| io.tick(callback));
    io.expect_sample(FRAMES - 1, [0.875, -0.875]);
    io.sources_unchanged();
}

fn graph_rejects(
    owner: &mut MonitorOutputControl,
    callback: &mut MonitorOutputCallback,
    io: &mut Io,
) {
    let d = owner
        .queue_audition_block(u64::MAX - 1, source(0.5, 0.5))
        .unwrap();
    // This physical tick is 5. A rejected audition must not let its
    // sequence change the ordinary monitor clock; next remains 6.
    assert!(matches!(
        no_heap(|| callback.process_audition(&d, &mut io.ports())),
        Err(MonitorAuditionError::RouteRejected)
    ));
    io.expect_silence();
    assert_eq!(d.receipt(), None);

    ordinary(owner, 6, MonitorRoute::Playback).unwrap();
    no_heap(|| io.tick(callback));
    io.expect_sample(FRAMES - 1, [0.875, -0.875]);

    let e = owner.queue_audition_block(7, source(0.5, 0.5)).unwrap();
    assert_eq!(
        ordinary(owner, 8, MonitorRoute::Playback),
        Err(MonitorRtControlError::ChannelFull)
    );
    assert!(matches!(
        no_heap(|| callback.process_audition(&e, &mut io.ports())),
        Err(MonitorAuditionError::RouteRejected)
    ));
    io.expect_silence();
    assert_eq!(e.receipt(), None);
    ordinary(owner, 8, MonitorRoute::Input).unwrap();
    no_heap(|| io.tick(callback));
    io.expect_sample(FRAMES - 1, [0.75, -0.75]);
    io.sources_unchanged();
}

// stats_alloc measures the process allocator, so keep one test in this binary.
#[test]
fn tagged_audition_copies_only_exact_owned_blocks_without_rt_heap() {
    let (mut owner, mut callback) = fixture();
    let mut io = Io {
        master: MASTER,
        raw: RAW,
        monitor: [[1.0; FRAMES]; 2],
    };
    switch(&mut owner, &mut callback, &mut io);
    cancel(&mut owner, &mut callback, &mut io);
    graph_rejects(&mut owner, &mut callback, &mut io);

    assert!(matches!(
        owner.queue_audition_block(9, source(f32::NAN, 0.25)),
        Err(MonitorAuditionError::Block)
    ));
    let stale = owner.queue_audition_block(9, source(0.5, 0.5)).unwrap();
    drop(owner);
    assert!(matches!(
        no_heap(|| callback.process_audition(&stale, &mut io.ports())),
        Err(MonitorAuditionError::Expired)
    ));
    io.expect_silence();
    assert_eq!(stale.receipt(), None);
    io.sources_unchanged();
}

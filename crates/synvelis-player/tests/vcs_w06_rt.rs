//! Apply 保持中の本番 RT process と PCM/no-alloc の headless 検証。

use std::alloc::System;

use ruviform_audio::typed::{
    Compiler, CompilerConfig, DEFAULT_ALIGNMENT, FactoryError, GraphRuntime, InstalledInfo,
    PrepareOutcome, RtRuntime,
};
use ruviform_audio_core::{AudioFormat, ChannelLayout, SampleFormat, SampleRate};
use ruviform_graph::{
    ConnDef, Direction, EdgeDelay, GraphBuilder, NodeDef, NodeId, NodeKind, NodeSpec, PortDef,
    PortId, PortRef, Validator,
};
use ruviform_rt::RtContext;
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};
use synvelis_player::{
    MonitorRoute, MonitorRtControl, MonitorRtNode, MonitorRtNodeConfig, MonitorRtSegment,
};

#[global_allocator]
static ALLOC: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

const FRAMES: usize = 128;
const WARM_BLOCKS: usize = 8;
const MEASURED_BLOCKS: usize = 64;

fn fmt() -> AudioFormat {
    AudioFormat {
        sample_rate: SampleRate::new(48_000).unwrap(),
        layout: ChannelLayout::Stereo,
        sample_format: SampleFormat::F32,
    }
}

fn audio_port(direction: Direction) -> PortDef {
    PortDef {
        direction,
        role: ruviform_graph::PortRole::Main,
        format: ruviform_graph::PortFormat::Audio(fmt()),
        multiplicity: ruviform_graph::Multiplicity::unbounded(0),
        capabilities: Vec::new(),
        availability: ruviform_graph::Availability::Always,
        activation: ruviform_graph::Activation::Enabled,
    }
}

fn compiler_config() -> CompilerConfig {
    CompilerConfig {
        max_frames: 256,
        alignment: DEFAULT_ALIGNMENT,
        max_slots: 32,
        max_channels: 4,
        max_delay_lines: 4,
        max_delay_frames: 4096,
        max_processors: 8,
    }
}

struct Drive {
    rt: RtRuntime,
    ctx: RtContext,
    playback_source: PortId,
    monitor_source: PortId,
    monitor_sink: PortId,
    playback: Vec<Vec<f32>>,
    monitor_input: Vec<Vec<f32>>,
}

impl Drive {
    fn process_block(&mut self) -> (f32, f32) {
        {
            let mut slot = self
                .rt
                .input_writer(self.playback_source, FRAMES)
                .expect("playback input");
            for (channel, samples) in self.playback[..2].iter().enumerate() {
                slot.data.channel_mut(channel).unwrap()[..FRAMES]
                    .copy_from_slice(&samples[..FRAMES]);
            }
        }
        {
            let mut slot = self
                .rt
                .input_writer(self.monitor_source, FRAMES)
                .expect("monitor input");
            for (channel, samples) in self.monitor_input[..2].iter().enumerate() {
                slot.data.channel_mut(channel).unwrap()[..FRAMES]
                    .copy_from_slice(&samples[..FRAMES]);
            }
        }
        self.rt.process(FRAMES, &self.ctx).expect("process");
        let output = self
            .rt
            .output_reader(self.monitor_sink)
            .expect("monitor output");
        for channel in 0..2 {
            let samples = output.data.channel(channel).unwrap();
            for (frame, sample) in samples.iter().enumerate().take(FRAMES) {
                let expected = if (16..64).contains(&frame) {
                    Some(self.monitor_input[channel][frame])
                } else if frame >= 80 {
                    Some(self.playback[channel][frame])
                } else {
                    None
                };
                if let Some(expected) = expected {
                    assert!((*sample - expected).abs() < 0.000_001);
                }
            }
        }
        (
            output.data.channel(0).unwrap()[0],
            output.data.channel(0).unwrap()[96],
        )
    }
}

struct MonitorGraph {
    graph: ruviform_graph::ValidatedGraph,
    playback_source: PortId,
    monitor_source: PortId,
    monitor_sink: PortId,
    monitor_node: NodeId,
}

fn build_monitor_graph() -> MonitorGraph {
    let mut builder = GraphBuilder::new();
    let (playback_source, playback_source_ports) = builder.add_node(&NodeDef {
        kind: NodeKind::Source,
        ports: vec![audio_port(Direction::Output)],
    });
    let (monitor_source, monitor_source_ports) = builder.add_node(&NodeDef {
        kind: NodeKind::Source,
        ports: vec![audio_port(Direction::Output)],
    });
    let (monitor_node, monitor_ports) = builder.add_node(&NodeDef {
        kind: NodeKind::Processor,
        ports: vec![
            audio_port(Direction::Input),
            audio_port(Direction::Input),
            audio_port(Direction::Output),
        ],
    });
    let (monitor_sink, monitor_sink_ports) = builder.add_node(&NodeDef {
        kind: NodeKind::Sink,
        ports: vec![audio_port(Direction::Input)],
    });
    let connect = |from: PortRef, to: PortRef| ConnDef {
        from,
        to,
        delay: EdgeDelay::Zero,
        channel_map: None,
    };
    let port_ref = |node, port| PortRef { node, port };
    builder.connect(&connect(
        port_ref(playback_source, playback_source_ports[0]),
        port_ref(monitor_node, monitor_ports[0]),
    ));
    builder.connect(&connect(
        port_ref(monitor_source, monitor_source_ports[0]),
        port_ref(monitor_node, monitor_ports[1]),
    ));
    builder.connect(&connect(
        port_ref(monitor_node, monitor_ports[2]),
        port_ref(monitor_sink, monitor_sink_ports[0]),
    ));
    MonitorGraph {
        graph: Validator::validate(&builder.build()).expect("graph validates"),
        playback_source: playback_source_ports[0],
        monitor_source: monitor_source_ports[0],
        monitor_sink: monitor_sink_ports[0],
        monitor_node,
    }
}

fn compile_monitor_runtime(
    graph: &ruviform_graph::ValidatedGraph,
    monitor_node_id: NodeId,
    node: MonitorRtNode,
) -> (GraphRuntime, RtRuntime) {
    let mut processor = Some(node);
    let mut factory = move |spec: &NodeSpec,
                            _existing: Option<&InstalledInfo>|
          -> Result<PrepareOutcome, FactoryError> {
        if spec.kind() == NodeKind::Processor {
            assert_eq!(spec.id(), monitor_node_id);
            Ok(PrepareOutcome::New(Box::new(
                processor.take().expect("one monitor processor"),
            )))
        } else {
            Ok(PrepareOutcome::Boundary)
        }
    };
    let (mut runtime, rt) = GraphRuntime::new(&compiler_config(), 8, 8);
    let compiled = Compiler::new(compiler_config())
        .compile(
            graph,
            &mut factory,
            runtime.registry(),
            runtime.allocator(),
            runtime.generation() + 1,
        )
        .expect("monitor graph compiles");
    runtime.publish(compiled).expect("publish");
    (runtime, rt)
}

fn plane(base: f32) -> Vec<Vec<f32>> {
    (0..2)
        .map(|channel| {
            (0..FRAMES)
                .map(|frame| {
                    base + f32::from(u8::try_from(channel).unwrap()) * 0.1
                        + f32::from(u8::try_from(frame).unwrap()) * 0.0001
                })
                .collect()
        })
        .collect()
}

fn fixture() -> (GraphRuntime, Drive, MonitorRtControl) {
    let (node, mut control) = MonitorRtNode::new(MonitorRtNodeConfig {
        format: fmt(),
        max_block_frames: 256,
        ramp_frames: 16,
        control_capacity: WARM_BLOCKS + MEASURED_BLOCKS + 8,
    })
    .expect("monitor node config");
    let graph = build_monitor_graph();
    let (runtime, rt) = compile_monitor_runtime(&graph.graph, graph.monitor_node, node);

    let segments = [
        MonitorRtSegment::new(0, 64, MonitorRoute::Input),
        MonitorRtSegment::new(64, u32::try_from(FRAMES).unwrap(), MonitorRoute::Playback),
    ];
    for sequence in 0..(WARM_BLOCKS + MEASURED_BLOCKS) {
        control
            .push_tile(
                u64::try_from(sequence).unwrap(),
                u32::try_from(FRAMES).unwrap(),
                &segments,
            )
            .expect("schedule fits control capacity");
    }

    let drive = Drive {
        rt,
        ctx: RtContext::mint(),
        playback_source: graph.playback_source,
        monitor_source: graph.monitor_source,
        monitor_sink: graph.monitor_sink,
        playback: plane(0.5),
        monitor_input: plane(-0.25),
    };
    (runtime, drive, control)
}

#[path = "../../synvelis-project/tests/fixtures/vcs-w06/mod.rs"]
mod merge_fixture;

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use synvelis_project::diff::ComparisonDomain::Arrangement;
use synvelis_project::merge::{
    ConflictSelection, ResolveOutcome, ResolveServices, apply_resolution,
};
use synvelis_project::{
    ApplyJournal, ApplyJournalError, ApplyJournalRecord, ApplyJournalState, DirectoryApplyJournal,
    ProjectRevision, SnapshotCancel,
};

struct PendingGate<'a> {
    disk: DirectoryApplyJournal,
    entered: &'a AtomicBool,
    release: &'a AtomicBool,
}

impl ApplyJournal for PendingGate<'_> {
    fn load(&mut self, key: &str) -> Result<Option<ApplyJournalRecord>, ApplyJournalError> {
        self.disk.load(key)
    }

    fn store(&mut self, record: ApplyJournalRecord) -> Result<(), ApplyJournalError> {
        let pending = matches!(record.state, ApplyJournalState::Pending);
        self.disk.store(record)?;
        if pending {
            let deadline = Instant::now() + Duration::from_secs(30);
            self.entered.store(true, Ordering::Release);
            while !self.release.load(Ordering::Acquire) {
                if Instant::now() >= deadline {
                    return Err(ApplyJournalError::Io("test-only gate timeout".into()));
                }
                thread::sleep(Duration::from_millis(1));
            }
        }
        Ok(())
    }
}

#[test]
fn rt_vcsw_fault_06_process_continues_during_pending_apply() {
    use merge_fixture::{PinnedPlan, Temp, capture, trio, writer};

    let temp = Temp::new();
    let [base, ours, theirs] = trio();
    let plans = PinnedPlan::new([&base, &ours, &theirs].map(capture), &[Arrangement]);
    let intent = plans.intent(ConflictSelection::Theirs).unwrap();
    let (_runtime, mut drive, control) = fixture();
    for _ in 0..WARM_BLOCKS {
        drive.process_block();
    }
    let entered = AtomicBool::new(false);
    let release = AtomicBool::new(false);
    thread::scope(|scope| {
        let worker = scope.spawn(|| {
            let mut controller = writer(&ours);
            let receipt = apply_resolution(
                &mut controller,
                &intent,
                &ResolveServices {
                    plans: &plans,
                    assets: None,
                },
                &mut PendingGate {
                    disk: DirectoryApplyJournal::new(&temp.0),
                    entered: &entered,
                    release: &release,
                },
                &SnapshotCancel::new(),
            );
            assert_eq!(receipt.outcome, ResolveOutcome::Applied);
            assert_eq!(controller.live(), &theirs);
            assert_eq!(controller.live_revision(), ProjectRevision(1));
            assert!(controller.undo().unwrap());
            assert_eq!(controller.live(), &ours);
            assert!(!controller.undo().unwrap());
        });
        let deadline = Instant::now() + Duration::from_secs(20);
        while !entered.load(Ordering::Acquire) {
            assert!(!worker.is_finished(), "Apply が gate 前に終了した");
            assert!(Instant::now() < deadline, "Apply が gate に到達しない");
            thread::sleep(Duration::from_millis(1));
        }
        let heap_delta = {
            let region = Region::new(ALLOC);
            for _ in 0..MEASURED_BLOCKS {
                drive.process_block();
            }
            region.change()
        };
        let held_during_process = !worker.is_finished() && !release.load(Ordering::Acquire);
        release.store(true, Ordering::Release);
        worker.join().unwrap();
        assert!(held_during_process);
        assert_eq!(heap_delta.allocations, 0);
        assert_eq!(heap_delta.reallocations, 0);
        assert_eq!(heap_delta.deallocations, 0);
        let status = control.status();
        assert_eq!(
            status.applied_blocks(),
            (WARM_BLOCKS + MEASURED_BLOCKS) as u64
        );
        assert_eq!(
            status.output_frames(),
            ((WARM_BLOCKS + MEASURED_BLOCKS) * FRAMES) as u64
        );
        assert_eq!(status.schedule_contract_violations(), 0);
        assert_eq!(status.input_missing_blocks(), 0);
        println!(
            "VCSW-FAULT-06-process held=true blocks=64 frames=8192 pcm=direct-input-oracle alloc=0 realloc=0 dealloc=0 apply=Applied undo=1"
        );
    });
}

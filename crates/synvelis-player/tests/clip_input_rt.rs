//! Clip input feeding RT contract evidence: `ClipPlayer` consumes a
//! prefetched media stream inside `RtRuntime::process` without heap
//! allocation or deallocation once warm.
//!
//! The prefetch producer/decode side is non-RT by upstream contract and is
//! driven only before the measured window. The window contains real clip
//! input feeding on every callback: the RT `PrefetchConsumer` is aligned,
//! each block consumes one prefetched PCM block, copies it through the clip
//! player's scratch planes, and writes the graph output.

use std::alloc::System;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ruviform_audio::typed::{
    Compiler, CompilerConfig, DEFAULT_ALIGNMENT, FactoryError, GraphRuntime, InstalledInfo,
    PrepareOutcome, RtRuntime,
};
use ruviform_audio_core::{AudioFormat, ChannelLayout, SampleFormat, SampleRate};
use ruviform_graph::{
    ConnDef, Direction, EdgeDelay, GraphBuilder, NodeDef, NodeId, NodeKind, NodeSpec, PortDef,
    PortId, PortRef, Validator,
};
use ruviform_media_reader::{PrefetchConfig, PumpOutcome};
use ruviform_rt::RtContext;
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};
use synvelis_player::fixture::write_fixture;
use synvelis_player::import::{ImportRequest, import_local};
use synvelis_player::processor::ClipSync;
use synvelis_player::resolver::prepare;
use synvelis_player::{ClipPlayer, ClipWindow, PlaybackStats};
use synvelis_project::{CounterIdGenerator, Project, ProjectController, ProjectId};

#[global_allocator]
static ALLOC: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

const SAMPLE_RATE: u32 = 48_000;
const FRAMES: usize = 256;
const WARM_BLOCKS: usize = 4;
const MEASURED_BLOCKS: usize = 16;
const PREFETCH_BLOCKS: usize = 32;

fn scratch(name: &str) -> PathBuf {
    let dir = synvelis_test_support::test_tmp_dir().join(format!(
        "synvelis-clip-input-rt-{}-{}",
        name,
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn fmt() -> AudioFormat {
    AudioFormat {
        sample_rate: SampleRate::new(SAMPLE_RATE).unwrap(),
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
        max_frames: FRAMES,
        alignment: DEFAULT_ALIGNMENT,
        max_slots: 16,
        max_channels: 4,
        max_delay_lines: 2,
        max_delay_frames: 1024,
        max_processors: 4,
    }
}

fn import_fixture(
    controller: &mut ProjectController,
    root: &Path,
    path: &Path,
) -> synvelis_project::SourceId {
    write_fixture(path, 2, SAMPLE_RATE, PREFETCH_BLOCKS * FRAMES).unwrap();
    let outcome = import_local(
        controller,
        &ImportRequest {
            path: path.to_path_buf(),
            staging_root: root.join("staging"),
            media_root: root.join("media"),
            resume: None,
        },
    )
    .unwrap();
    outcome.commit.source_id
}

fn prepared_clip(root: &Path) -> synvelis_player::PreparedClip {
    let mut controller = ProjectController::new(
        Project::new(ProjectId::new(101), "clip-input-rt"),
        Box::new(CounterIdGenerator::new(1)),
    );
    let source = import_fixture(&mut controller, root, &root.join("input.wav"));
    prepare(
        controller.live(),
        source,
        &root.join("media"),
        &PrefetchConfig {
            block_frames: FRAMES,
            block_count: PREFETCH_BLOCKS,
            channels: 2,
            sample_rate: SAMPLE_RATE,
        },
    )
    .unwrap()
}

struct ClipGraph {
    graph: ruviform_graph::ValidatedGraph,
    clip_node: NodeId,
    sink_port: PortId,
}

fn build_clip_graph() -> ClipGraph {
    let mut builder = GraphBuilder::new();
    let (clip_node, clip_ports) = builder.add_node(&NodeDef {
        kind: NodeKind::Processor,
        ports: vec![audio_port(Direction::Output)],
    });
    let (sink_node, sink_ports) = builder.add_node(&NodeDef {
        kind: NodeKind::Sink,
        ports: vec![audio_port(Direction::Input)],
    });
    builder.connect(&ConnDef {
        from: PortRef {
            node: clip_node,
            port: clip_ports[0],
        },
        to: PortRef {
            node: sink_node,
            port: sink_ports[0],
        },
        delay: EdgeDelay::Zero,
        channel_map: None,
    });
    ClipGraph {
        graph: Validator::validate(&builder.build()).expect("clip graph validates"),
        clip_node,
        sink_port: sink_ports[0],
    }
}

fn compile_clip_runtime(
    graph: &ruviform_graph::ValidatedGraph,
    clip_node_id: NodeId,
    node: ClipPlayer,
) -> (GraphRuntime, RtRuntime) {
    let mut processor = Some(node);
    let mut factory = move |spec: &NodeSpec,
                            _existing: Option<&InstalledInfo>|
          -> Result<PrepareOutcome, FactoryError> {
        if spec.kind() == NodeKind::Processor {
            assert_eq!(spec.id(), clip_node_id);
            Ok(PrepareOutcome::New(Box::new(
                processor.take().expect("one clip processor"),
            )))
        } else {
            Ok(PrepareOutcome::Boundary)
        }
    };
    let (mut runtime, rt) = GraphRuntime::new(&compiler_config(), 4, 4);
    let compiled = Compiler::new(compiler_config())
        .compile(
            graph,
            &mut factory,
            runtime.registry(),
            runtime.allocator(),
            runtime.generation() + 1,
        )
        .expect("clip graph compiles");
    runtime.publish(compiled).expect("publish");
    (runtime, rt)
}

struct Drive {
    rt: RtRuntime,
    ctx: RtContext,
    clock: Arc<AtomicU64>,
    sink_port: PortId,
}

impl Drive {
    fn process_block(&mut self) -> (f32, f32) {
        self.rt.process(FRAMES, &self.ctx).expect("process");
        self.clock.fetch_add(FRAMES as u64, Ordering::Relaxed);
        let output = self.rt.output_reader(self.sink_port).expect("clip output");
        (
            output.data.channel(0).unwrap()[0],
            output.data.channel(1).unwrap()[0],
        )
    }
}

fn fixture() -> (GraphRuntime, Drive, Arc<PlaybackStats>) {
    let root = scratch("fixture");
    let mut prepared = prepared_clip(&root);
    for _ in 0..(PREFETCH_BLOCKS * 4) {
        if !matches!(prepared.producer.pump().unwrap(), PumpOutcome::Pushed) {
            break;
        }
    }

    let clock = Arc::new(AtomicU64::new(0));
    let stats = Arc::new(PlaybackStats::default());
    let total_frames = ((WARM_BLOCKS + MEASURED_BLOCKS) * FRAMES) as u64;
    let player = ClipPlayer::new(
        prepared.consumer,
        ClipWindow {
            engine_start: 0,
            engine_len: total_frames,
            source_start: 0,
            source_len: total_frames,
        },
        None,
        ClipSync {
            clock: Arc::clone(&clock),
            pending_seek: Arc::new(AtomicU64::new(0)),
            drain: Arc::new(AtomicU64::new(0)),
        },
        Arc::clone(&stats),
        FRAMES,
        2,
    );
    let graph = build_clip_graph();
    let (runtime, rt) = compile_clip_runtime(&graph.graph, graph.clip_node, player);
    (
        runtime,
        Drive {
            rt,
            ctx: RtContext::mint(),
            clock,
            sink_port: graph.sink_port,
        },
        stats,
    )
}

#[test]
fn rt_clip_player_prefetched_input_process_alloc_free() {
    let (_runtime, mut drive, stats) = fixture();

    for _ in 0..WARM_BLOCKS {
        let _ = drive.process_block();
    }

    let mut observed = 0.0_f32;
    {
        let region = Region::new(ALLOC);
        for _ in 0..MEASURED_BLOCKS {
            let (left, right) = drive.process_block();
            observed += left - right;
        }
        let delta = region.change();
        assert_eq!(delta.allocations, 0, "allocations: {delta:?}");
        assert_eq!(delta.deallocations, 0, "deallocations: {delta:?}");
        assert_eq!(delta.reallocations, 0, "reallocations: {delta:?}");
    }

    let snapshot = stats.snapshot();
    assert_eq!(
        snapshot.written,
        ((WARM_BLOCKS + MEASURED_BLOCKS) * FRAMES) as u64,
        "measured clip feeding did not consume real prefetched input: {snapshot:?}"
    );
    assert_eq!(snapshot.underrun, 0, "unexpected underrun: {snapshot:?}");
    assert!(observed.is_finite() && observed != 0.0);
}

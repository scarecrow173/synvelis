//! Dedicated monitor PCM boundary for an already negotiated audio sink.
//! Read-only playback/capture planes go through the existing monitor node;
//! its output cannot replace the original playback or capture planes.

mod audition;

pub use audition::{MonitorAuditionBlock, MonitorAuditionError, MonitorAuditionReceipt};

mod audition_scope;

pub use audition_scope::{MonitorAuditionBasis, MonitorAuditionPermit};

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use ruviform_audio::typed::{
    Compiler, CompilerConfig, FactoryError, GraphRuntime, InstalledInfo, PrepareOutcome,
    ProcessError, RtRuntime,
};
use ruviform_audio_core::AudioFormat;
use ruviform_graph::{
    Activation, Availability, ConnDef, Direction, EdgeDelay, GraphBuilder, GraphSpec, Multiplicity,
    NodeDef, NodeId, NodeKind, NodeSpec, PortDef, PortFormat, PortId, PortRef, PortRole, Validator,
};
use ruviform_rt::RtContext;

use super::{
    MonitorRtControl, MonitorRtNode, MonitorRtNodeConfig, MonitorRtNodeError, MonitorRtStatus,
};

/// Failure to set up or process the separately owned monitor output.
#[derive(Debug)]
pub enum MonitorOutputError {
    /// The declared sink format or block/queue geometry is invalid.
    Configuration(MonitorRtNodeError),
    /// The negotiated dimensions exceed this bounded monitor adapter.
    Budget,
    /// Validated graph compilation/installation failed off RT.
    Graph(String),
    /// The negotiated output owner was retired before this callback.
    Retired,
    /// Planes were not the negotiated size or layout.
    Shape,
    /// The prepared graph failed to process the block.
    Process(ProcessError),
    /// A required slot could not be opened.
    Endpoint,
}

/// Non-RT ownership of the monitor graph and its existing schedule lane.
pub struct MonitorOutputControl {
    control: MonitorRtControl,
    graph: GraphRuntime,
    live: Arc<AtomicBool>,
    format: AudioFormat,
    audition_generation: u64,
}

impl Drop for MonitorOutputControl {
    fn drop(&mut self) {
        self.live.store(false, Ordering::Release);
    }
}

impl MonitorOutputControl {
    /// Existing route and metronome producer. Submit only off RT.
    pub fn schedule(&mut self) -> &mut MonitorRtControl {
        self.graph.collect();
        &mut self.control
    }
}

/// Single callback owner. The backend supplies distinct PCM buffers;
/// this adapter does not open, negotiate, or claim any OS endpoint.
pub struct MonitorOutputCallback {
    rt: RtRuntime,
    context: RtContext,
    playback: PortId,
    capture: PortId,
    monitor: PortId,
    max_frames: usize,
    channels: usize,
    live: Arc<AtomicBool>,
    status: Arc<MonitorRtStatus>,
}

fn audio_port(direction: Direction, format: AudioFormat) -> PortDef {
    PortDef {
        direction,
        role: PortRole::Main,
        format: PortFormat::Audio(format),
        multiplicity: Multiplicity::unbounded(0),
        capabilities: Vec::new(),
        availability: Availability::Always,
        activation: Activation::Enabled,
    }
}

fn graph_error(error: impl std::fmt::Debug) -> MonitorOutputError {
    MonitorOutputError::Graph(format!("{error:?}"))
}

struct MonitorGraph {
    spec: GraphSpec,
    processor: NodeId,
    playback: PortId,
    capture: PortId,
    monitor: PortId,
}

fn monitor_graph(format: AudioFormat) -> MonitorGraph {
    let mut builder = GraphBuilder::new();
    let output_port = audio_port(Direction::Output, format);
    let input = || audio_port(Direction::Input, format);
    let mut source = || {
        builder.add_node(&NodeDef {
            kind: NodeKind::Source,
            ports: vec![output_port.clone()],
        })
    };
    let (playback, playback_ports) = source();
    let (capture, capture_ports) = source();
    let (processor, ports) = builder.add_node(&NodeDef {
        kind: NodeKind::Processor,
        ports: vec![input(), input(), output_port],
    });
    let (monitor, monitor_ports) = builder.add_node(&NodeDef {
        kind: NodeKind::Sink,
        ports: vec![input()],
    });
    for (from, to) in [
        (
            PortRef {
                node: playback,
                port: playback_ports[0],
            },
            PortRef {
                node: processor,
                port: ports[0],
            },
        ),
        (
            PortRef {
                node: capture,
                port: capture_ports[0],
            },
            PortRef {
                node: processor,
                port: ports[1],
            },
        ),
        (
            PortRef {
                node: processor,
                port: ports[2],
            },
            PortRef {
                node: monitor,
                port: monitor_ports[0],
            },
        ),
    ] {
        builder.connect(&ConnDef {
            from,
            to,
            delay: EdgeDelay::Zero,
            channel_map: None,
        });
    }
    MonitorGraph {
        spec: builder.build(),
        processor,
        playback: playback_ports[0],
        capture: capture_ports[0],
        monitor: monitor_ports[0],
    }
}

/// Compile a bounded graph around one existing monitor node. No decoder,
/// capture mutation or master tap replacement is installed.
///
/// # Errors
/// Invalid geometry or graph preparation failure.
pub fn prepare_monitor_output(
    config: MonitorRtNodeConfig,
) -> Result<(MonitorOutputControl, MonitorOutputCallback), MonitorOutputError> {
    let channels = config.format.layout.channels() as usize;
    if channels > 32 || config.max_block_frames > 8192 || config.control_capacity > 64 {
        return Err(MonitorOutputError::Budget);
    }
    let (node, control) = MonitorRtNode::new(config).map_err(MonitorOutputError::Configuration)?;
    let MonitorGraph {
        spec,
        processor,
        playback,
        capture,
        monitor,
    } = monitor_graph(config.format);
    let graph = Validator::validate(&spec).map_err(graph_error)?;
    let mut node = Some(node);
    let mut factory =
        |spec: &NodeSpec, _: Option<&InstalledInfo>| -> Result<PrepareOutcome, FactoryError> {
            if spec.id() == processor {
                // Graph preparation visits this fixed node once.
                Ok(PrepareOutcome::New(Box::new(node.take().ok_or_else(
                    || FactoryError::from("duplicate monitor node preparation"),
                )?)))
            } else {
                Ok(PrepareOutcome::Boundary)
            }
        };
    let compiler = CompilerConfig {
        max_frames: config.max_block_frames,
        max_slots: 16,
        max_channels: channels,
        max_delay_lines: 1,
        max_delay_frames: 1,
        max_processors: 8,
        ..CompilerConfig::default()
    };
    let (mut owner, rt) = GraphRuntime::new(&compiler, 4, 4);
    let plan = Compiler::new(compiler)
        .compile(
            &graph,
            &mut factory,
            owner.registry(),
            owner.allocator(),
            owner.generation() + 1,
        )
        .map_err(graph_error)?;
    owner.publish(plan).map_err(graph_error)?;
    let live = Arc::new(AtomicBool::new(true));
    let status = Arc::clone(control.status());
    Ok((
        MonitorOutputControl {
            control,
            graph: owner,
            live: live.clone(),
            format: config.format,
            audition_generation: 0,
        },
        MonitorOutputCallback {
            rt,
            context: RtContext::mint(),
            playback,
            capture,
            monitor,
            max_frames: config.max_block_frames,
            channels,
            live,
            status,
        },
    ))
}

impl MonitorOutputCallback {
    /// Produce monitor audio into caller-owned, separately scoped PCM.
    /// This does not allocate or mutate the capture/playback inputs.
    /// Retirement is checked on entry. This does not wait for or cancel
    /// a callback already in flight; device teardown is the driver's job.
    ///
    /// # Errors
    /// Retired owner, invalid geometry, missing ports or graph processing
    /// failure. Only monitor output is silenced on an error.
    pub fn process(
        &mut self,
        playback: &[&[f32]],
        capture: &[&[f32]],
        monitor: &mut [&mut [f32]],
    ) -> Result<(), MonitorOutputError> {
        let result = if self.live.load(Ordering::Acquire) {
            self.process_inner(playback, Some(capture), monitor)
        } else {
            Err(MonitorOutputError::Retired)
        };
        if result.is_err() {
            silence(monitor);
        }
        result
    }

    fn process_inner(
        &mut self,
        playback: &[&[f32]],
        capture: Option<&[&[f32]]>,
        monitor: &mut [&mut [f32]],
    ) -> Result<(), MonitorOutputError> {
        let frames = monitor.first().map_or(0, |plane| plane.len());
        if frames == 0
            || frames > self.max_frames
            || playback.len() != self.channels
            || capture.is_some_and(|planes| {
                planes.len() != self.channels || planes.iter().any(|plane| plane.len() != frames)
            })
            || monitor.len() != self.channels
            || playback.iter().any(|plane| plane.len() != frames)
            || monitor.iter().any(|plane| plane.len() != frames)
        {
            return Err(MonitorOutputError::Shape);
        }
        for (endpoint, planes) in [(self.playback, Some(playback)), (self.capture, capture)] {
            let mut writer = self
                .rt
                .input_writer(endpoint, frames)
                .ok_or(MonitorOutputError::Endpoint)?;
            for channel in 0..self.channels {
                let dest = writer
                    .data
                    .channel_mut(channel)
                    .ok_or(MonitorOutputError::Endpoint)?;
                if let Some(plane) = planes.and_then(|input| input.get(channel)) {
                    dest[..frames].copy_from_slice(plane);
                } else {
                    // A dedicated audition supplies silence, never raw capture.
                    dest[..frames].fill(0.0);
                }
            }
        }
        self.rt
            .process(frames, &self.context)
            .map_err(MonitorOutputError::Process)?;
        let reader = self
            .rt
            .output_reader(self.monitor)
            .ok_or(MonitorOutputError::Endpoint)?;
        for (channel, plane) in monitor.iter_mut().enumerate() {
            let data = reader
                .data
                .channel(channel)
                .ok_or(MonitorOutputError::Endpoint)?;
            plane.copy_from_slice(&data[..frames]);
        }
        Ok(())
    }
}

fn silence(monitor: &mut [&mut [f32]]) {
    for plane in monitor {
        plane.fill(0.0);
    }
}

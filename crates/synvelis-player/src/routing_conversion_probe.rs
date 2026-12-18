//! Read-only preview of the two defined strip-main conversion presets.
//! The isolated graph processes signed test signals, never project audio.

use ruviform_audio::typed::{
    ChannelMatrixProcessor, Compiler, CompilerConfig, FactoryError, GraphRuntime, InstalledInfo,
    MatrixBudget, MatrixRow, NodeFactory, PrepareOutcome, Tap,
};
use ruviform_audio_core::{AudioFormat, ChannelLayout, SampleFormat, SampleRate};
use ruviform_graph::{
    Activation, Availability, ConnDef, Direction, EdgeDelay, GraphBuilder, Multiplicity, NodeDef,
    NodeKind, NodeSpec, PortDef, PortFormat, PortRef, PortRole, Validator,
};
use ruviform_rt::RtContext;
use serde::Serialize;
use synvelis_project::{PortBinding, PortDirection, PortOwner, SemanticPort};

const N: usize = 4;
const LEFT: [f32; N] = [1.0, 0.0, 1.0, 1.0];
const RIGHT: [f32; N] = [0.0, 1.0, 1.0, -1.0];
const MONO: [f32; N] = [1.0, 0.0, -1.0, 0.25];

#[derive(Copy, Clone)]
enum Preset {
    StereoMean,
    MonoDuplicate,
}

struct Definition {
    name: &'static str,
    input_layout: ChannelLayout,
    output_layout: ChannelLayout,
    // Row = output channel, column = input channel (L, R for stereo).
    rows: &'static [&'static [f64]],
}

impl Preset {
    fn definition(self) -> Definition {
        match self {
            Self::StereoMean => Definition {
                name: "stereo-arithmetic-mean",
                input_layout: ChannelLayout::Stereo,
                output_layout: ChannelLayout::Mono,
                rows: &[&[0.5, 0.5]],
            },
            Self::MonoDuplicate => Definition {
                name: "mono-unity-duplicate",
                input_layout: ChannelLayout::Mono,
                output_layout: ChannelLayout::Stereo,
                rows: &[&[1.0], &[1.0]],
            },
        }
    }
}

struct Factory(Option<ChannelMatrixProcessor>);
impl NodeFactory for Factory {
    fn prepare(
        &mut self,
        node: &NodeSpec,
        _: Option<&InstalledInfo>,
    ) -> Result<PrepareOutcome, FactoryError> {
        if node.kind() != NodeKind::Processor {
            return Ok(PrepareOutcome::Boundary);
        }
        self.0
            .take()
            .ok_or_else(|| FactoryError::from("unexpected extra processor"))?
            .for_node(node)
    }
}

fn port(direction: Direction, format: AudioFormat) -> PortDef {
    PortDef {
        direction,
        role: PortRole::Main,
        format: PortFormat::Audio(format),
        multiplicity: Multiplicity::unbounded(0),
        capabilities: vec![],
        availability: Availability::Always,
        activation: Activation::Enabled,
    }
}

/// Samples are channel-major and signed, on the same frame grid. Only the
/// isolated runtime is exercised; no live/offline route is activated.
#[derive(Debug, Serialize)]
pub struct ConversionProbe {
    /// Stable preset identifier.
    pub preset: &'static str,
    /// Output rows × input columns. Two-channel planes are ordered left, right.
    pub coefficients: &'static [&'static [f64]],
    /// Fixed preview rate, independent of the current engine and hardware.
    pub sample_rate_hz: u32,
    /// Compiled latency of the actual probe graph.
    pub latency_frames: u32,
    /// Input signal sent to the graph.
    pub input: Vec<Vec<f32>>,
    /// Samples read from the graph sink (not predicted from the coefficients).
    pub output: Vec<Vec<f32>>,
}

/// Probe a fixed output-to-input route between resolved internal strip-main
/// ports. Equal layouts use ordinary identity routing, outside this API.
///
/// # Errors
/// Returns the failing stage or an unsupported endpoint/layout. No fallback
/// exists for unknown layouts, unresolved bindings, or plugin channel ordering.
pub fn probe_strip_conversion(
    source: &SemanticPort,
    target: &SemanticPort,
) -> Result<ConversionProbe, &'static str> {
    let internal_main = |p: &SemanticPort| {
        matches!(p.owner, PortOwner::Strip(_))
            && p.role == synvelis_project::PortRole::Main
            && p.binding == PortBinding::Internal
    };
    if !internal_main(source)
        || !internal_main(target)
        || source.owner == target.owner
        || source.direction != PortDirection::Output
        || target.direction != PortDirection::Input
    {
        return Err("expected different resolved internal strip main output/input ports");
    }
    let preset = match (source.channels, target.channels) {
        (2, 1) => Preset::StereoMean,
        (1, 2) => Preset::MonoDuplicate,
        _ => return Err("no mono/stereo conversion preset for these layouts"),
    };
    run(preset)
}

fn run(preset: Preset) -> Result<ConversionProbe, &'static str> {
    let def = preset.definition();
    let rate = SampleRate::new(48_000).map_err(|_| "invalid preview rate")?;
    let fmt = |layout| AudioFormat {
        sample_rate: rate,
        layout,
        sample_format: SampleFormat::F32,
    };
    let (from, to) = (fmt(def.input_layout), fmt(def.output_layout));
    let rows: Vec<_> = def
        .rows
        .iter()
        .map(|row| {
            MatrixRow::Sum(
                (0_u16..)
                    .zip(row.iter().copied())
                    .map(|(src, gain)| Tap { src, gain })
                    .collect(),
            )
        })
        .collect();
    let matrix = ChannelMatrixProcessor::prepare(
        from,
        to,
        &rows,
        MatrixBudget {
            max_frames: N,
            max_inputs: 2,
            max_outputs: 2,
            max_taps: 2,
            max_macs_per_block: 2 * N,
        },
    )
    .map_err(|_| "matrix preparation failed")?;
    let (spec, input_port, output_port) = probe_graph(from, to);
    let validated = Validator::validate(&spec).map_err(|_| "graph validation failed")?;
    let config = CompilerConfig {
        max_frames: N,
        max_channels: 2,
        max_slots: 8,
        max_delay_lines: 1,
        max_delay_frames: 1,
        max_processors: 1,
        ..CompilerConfig::default()
    };
    let (mut graph, mut rt) = GraphRuntime::new(&config, 8, 8);
    let plan = Compiler::new(config)
        .compile(
            &validated,
            &mut Factory(Some(matrix)),
            graph.registry(),
            graph.allocator(),
            1,
        )
        .map_err(|_| "graph compilation failed")?;
    let latency_frames = plan.plan.total_latency;
    graph
        .publish(plan)
        .map_err(|_| "probe graph publication failed")?;
    let input = match preset {
        Preset::StereoMean => vec![LEFT.to_vec(), RIGHT.to_vec()],
        Preset::MonoDuplicate => vec![MONO.to_vec()],
    };
    {
        let mut slot = rt
            .input_writer(input_port, N)
            .ok_or("probe source unavailable")?;
        for (ch, samples) in input.iter().enumerate() {
            slot.data
                .channel_mut(ch)
                .and_then(|p| p.get_mut(..N))
                .ok_or("invalid source shape")?
                .copy_from_slice(samples);
        }
    }
    rt.process(N, &RtContext::mint())
        .map_err(|_| "probe processing failed")?;
    let slot = rt
        .output_reader(output_port)
        .ok_or("probe sink unavailable")?;
    let output = (0..usize::from(slot.channels))
        .map(|ch| {
            slot.data
                .channel(ch)
                .and_then(|p| p.get(..N))
                .map(<[f32]>::to_vec)
                .ok_or("invalid sink shape")
        })
        .collect::<Result<_, _>>()?;
    Ok(ConversionProbe {
        preset: def.name,
        coefficients: def.rows,
        sample_rate_hz: 48_000,
        latency_frames,
        input,
        output,
    })
}

fn probe_graph(
    from: AudioFormat,
    to: AudioFormat,
) -> (
    ruviform_graph::GraphSpec,
    ruviform_graph::PortId,
    ruviform_graph::PortId,
) {
    let mut b = GraphBuilder::new();
    let (src, sp) = b.add_node(&NodeDef {
        kind: NodeKind::Source,
        ports: vec![port(Direction::Output, from)],
    });
    let (mat, mp) = b.add_node(&NodeDef {
        kind: NodeKind::Processor,
        ports: vec![port(Direction::Input, from), port(Direction::Output, to)],
    });
    let (sink, kp) = b.add_node(&NodeDef {
        kind: NodeKind::Sink,
        ports: vec![port(Direction::Input, to)],
    });
    let endpoint = |node, port| PortRef { node, port };
    for (from, to) in [
        (endpoint(src, sp[0]), endpoint(mat, mp[0])),
        (endpoint(mat, mp[1]), endpoint(sink, kp[0])),
    ] {
        b.connect(&ConnDef {
            from,
            to,
            delay: EdgeDelay::Zero,
            channel_map: None,
        });
    }
    (b.build(), sp[0], kp[0])
}

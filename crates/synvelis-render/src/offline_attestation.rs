//! Versioned canonicalization for the runtime transport/event program
//! digest used by scoped offline render attestations.
//!
//! The digest is computed from values the export actually stages and
//! drives, never from the attestation being checked. Schema v1 is a
//! positional JSON array; changing any field order or meaning requires
//! a new schema tag.

use ruviform_audio_core::{AudioFormat, ChannelLayout};
use ruviform_media_core::{MediaTime, TimeBase, TransportCommand, TransportPlan};
use ruviform_plugin_core::EventKind;
use serde_json::json;
use sha2::{Digest, Sha256};
use synvelis_player::lowering::ClipWindow;
use synvelis_project::{ProcessorId, SourceId};

use crate::spec::TailPolicy;

/// Canonical schema tag for [`runtime_transport_program_digest`].
pub const TRANSPORT_PROGRAM_SCHEMA_V1: &str = "synvelis-offline-transport-program/1";

/// Export geometry that affects the render input or event timing.
#[derive(Clone, Debug)]
pub struct RuntimeDigestGeometry {
    /// Engine/output sample rate.
    pub sample_rate: u32,
    /// Semantic graph channel count.
    pub graph_channels: u16,
    /// Master output layout.
    pub output_layout: ChannelLayout,
    /// First emitted frame.
    pub range_start: u64,
    /// Exclusive emitted range end before tail.
    pub range_end: u64,
    /// Declared tail classification.
    pub tail: TailPolicy,
    /// Requested preroll.
    pub preroll: u64,
    /// Physical callback/max block bound.
    pub max_block: u32,
    /// First driven position after preroll clamping.
    pub play_pos: u64,
    /// Render job start passed to the sequential driver.
    pub job_start: u64,
    /// Render job end passed to the sequential driver.
    pub job_end: u64,
    /// Compiled graph latency included in the drive window.
    pub total_latency: u64,
    /// Output wire sample format, as stable debug text within schema v1.
    pub wire_format: String,
}

/// One decoded render input binding that affects the PCM entering the graph.
#[derive(Clone, Debug)]
pub struct RuntimeDigestSource {
    /// Frozen project source identity.
    pub source_id: SourceId,
    /// Verified content digest whose bytes were opened for decode.
    pub content_digest: String,
    /// Canonical decode format.
    pub canonical: AudioFormat,
    /// Engine/source window lowered for this playback node.
    pub window: ClipWindow,
    /// Engine-frame range this export actually decodes for the node.
    pub decode_range: std::ops::Range<u64>,
}

/// Node-scoped runtime transport input whose digest is attested.
pub struct RuntimeDigestNode<'a> {
    /// Semantic chain-processor scope.
    pub processor: ProcessorId,
    /// Attached control frame base.
    pub frame_base: TimeBase,
    /// Commands actually staged into the node control before rendering.
    pub commands: &'a [TransportCommand],
    /// Explicit event plan installed into the node, if any.
    pub plan: Option<&'a TransportPlan<EventKind>>,
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from_digit(u32::from(byte >> 4), 16).unwrap());
        out.push(char::from_digit(u32::from(byte & 0x0f), 16).unwrap());
    }
    out
}

/// SHA-256 lowercase hex helper shared by evidence-producing tests.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn base_json(base: TimeBase) -> serde_json::Value {
    json!([base.numerator(), base.denominator()])
}

fn media_time_json(time: MediaTime) -> serde_json::Value {
    json!([time.value(), base_json(time.base())])
}

fn command_json(command: &TransportCommand) -> serde_json::Value {
    match command {
        TransportCommand::Play => json!(["play"]),
        TransportCommand::Pause => json!(["pause"]),
        TransportCommand::Stop => json!(["stop"]),
        TransportCommand::Seek(position) => json!(["seek", media_time_json(*position)]),
        other => json!(["other", format!("{other:?}")]),
    }
}

fn format_json(format: AudioFormat) -> serde_json::Value {
    json!([
        format.sample_rate.get(),
        format!("{:?}", format.layout),
        format!("{:?}", format.sample_format),
    ])
}

fn tail_json(tail: TailPolicy) -> serde_json::Value {
    match tail {
        TailPolicy::None => json!(["none"]),
        TailPolicy::Known(frames) => json!(["known", frames]),
        TailPolicy::Estimated(frames) => json!(["estimated", frames]),
    }
}

fn event_json(event: &ruviform_media_core::ScheduledEvent<EventKind>) -> serde_json::Value {
    let payload = match event.payload {
        EventKind::ParamValue(param) => {
            json!(["param", param.param_id.0, param.value.get().to_bits(),])
        }
        other => json!(["other", format!("{other:?}")]),
    };
    json!([
        event.position_ticks(),
        event.position.value(),
        base_json(event.position.base()),
        event.source_sequence,
        format!("{:?}", event.plan_generation),
        event.transport_generation.map(|g| format!("{g:?}")),
        payload,
    ])
}

/// The node transport commands the offline export stages before rendering.
///
/// `play_pos` is already clamped to zero or positive. A zero start needs no
/// `Seek`; every render stages `Play` at control-due frame zero.
#[must_use]
pub fn offline_node_transport_commands(
    play_pos: u64,
    frame_base: TimeBase,
) -> Vec<TransportCommand> {
    let mut commands = Vec::with_capacity(2);
    if play_pos > 0 {
        commands.push(TransportCommand::Seek(MediaTime::new(
            i64::try_from(play_pos).unwrap_or(i64::MAX),
            frame_base,
        )));
    }
    commands.push(TransportCommand::Play);
    commands
}

/// Computes the schema-v1 canonical transport/event program digest.
///
/// The positional array contains export geometry, the attested node scope,
/// frame base, seek/play commands, event positions/source sequence/param id/
/// value bits, and every verified source/content input actually decoded for
/// the render. No bytes or digest from the attestation itself are inputs.
///
/// # Panics
/// Panics only if the finite schema-v1 JSON value cannot serialize, which is
/// unreachable for the owned numbers, strings, arrays and nulls used here.
#[must_use]
pub fn runtime_transport_program_digest(
    geometry: &RuntimeDigestGeometry,
    node: &RuntimeDigestNode<'_>,
    sources: &[RuntimeDigestSource],
) -> String {
    runtime_transport_program_digest_with_mapping(
        geometry,
        node,
        sources.iter().map(|source| (source, None)),
    )
}

/// Binds a loop's phase and exact period to the attested PCM inputs.
/// Natural bindings retain the original schema-v1 byte representation.
///
/// # Panics
/// Only if the same finite schema as the natural entry cannot serialize.
#[must_use]
pub fn runtime_transport_program_digest_with_mapping<'a>(
    geometry: &RuntimeDigestGeometry,
    node: &RuntimeDigestNode<'_>,
    sources: impl IntoIterator<
        Item = (
            &'a RuntimeDigestSource,
            Option<synvelis_player::loop_audio::LoopWindow>,
        ),
    >,
) -> String {
    let geometry_json = json!([
        geometry.sample_rate,
        geometry.graph_channels,
        format!("{:?}", geometry.output_layout),
        [geometry.range_start, geometry.range_end],
        tail_json(geometry.tail),
        geometry.preroll,
        geometry.max_block,
        geometry.play_pos,
        [geometry.job_start, geometry.job_end],
        geometry.total_latency,
        geometry.wire_format,
    ]);
    let commands: Vec<_> = node.commands.iter().map(command_json).collect();
    let events: Vec<_> = node.plan.map_or_else(Vec::new, |plan| {
        plan.events.iter().map(event_json).collect()
    });
    let plan_json = json!([
        node.plan.map_or(0, |plan| plan.generation.get()),
        node.plan.is_some_and(|plan| plan.tempo_map.is_some()),
        node.plan.map(|plan| format!("{:?}", plan.musical_ppqn)),
        events,
    ]);
    let mut schema = TRANSPORT_PROGRAM_SCHEMA_V1;
    let sources_json: Vec<_> = sources
        .into_iter()
        .map(|(source, mapping)| {
            let natural = json!([
                source.source_id.to_tagged(),
                source.content_digest,
                format_json(source.canonical),
                [
                    source.window.engine_start,
                    source.window.engine_len,
                    source.window.source_start,
                    source.window.source_len,
                ],
                [source.decode_range.start, source.decode_range.end],
            ]);
            if let Some(period) = mapping {
                schema = "synvelis-offline-transport-program/2";
                json!([
                    "loop-v1",
                    natural,
                    period.period().start,
                    period.period().end,
                    period.index(0)
                ])
            } else {
                natural
            }
        })
        .collect();
    sha256_hex(
        &serde_json::to_vec(&json!([
            schema,
            geometry_json,
            node.processor.to_tagged(),
            base_json(node.frame_base),
            commands,
            plan_json,
            sources_json,
        ]))
        .unwrap(),
    )
}

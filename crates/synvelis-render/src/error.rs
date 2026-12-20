//! Typed export failure classes. Every variant names a distinct stage
//! so a caller can report exactly where an export died; a failure
//! never produces a receipt and never reaches the destination.

use std::fmt;
use std::path::PathBuf;

use synvelis_player::ResolveError;
use synvelis_project::{AssetId, ClipId, CompId, ProcessorId, RoutingFault, SourceId};

use ruviform_audio::render::RenderError;

/// Refusal before any output begins. Every variant maps to one
/// preflight obligation of the export contract — detectable without
/// touching the destination.
#[derive(Debug)]
#[non_exhaustive]
pub enum PreflightError {
    /// A non-muted clip references a source absent from the project.
    MissingSource {
        /// The clip.
        clip_id: ClipId,
        /// The unresolved source.
        source_id: SourceId,
    },
    /// The backing asset registration is absent.
    MissingAsset {
        /// The missing asset.
        asset_id: AssetId,
    },
    /// The source exists but is below `Verified`.
    UnverifiedSource {
        /// The source.
        source_id: SourceId,
        /// Its current state label.
        state: String,
    },
    /// Non-PCM codec, or a source rate that cannot match the engine
    /// (implicit resampling is forbidden).
    UnsupportedCodec {
        /// The offending source.
        source_id: SourceId,
        /// Underlying diagnostic.
        detail: String,
    },
    /// `tail` was left unclassified — the export cannot bound how far
    /// past `range_end` processing must run.
    UnknownTail,
    /// `end <= start`, a zero engine rate, or an out-of-representation
    /// value.
    InvalidRange {
        /// Human-readable detail.
        detail: String,
    },
    /// The WAV backend does not accept the requested output shape.
    InsufficientCapability {
        /// Human-readable detail.
        detail: String,
    },
    /// Explicit broadcast metadata is not embeddable in the bounded BWF
    /// profile, or metadata was supplied without an explicit time reference.
    InvalidBroadcastMetadata {
        /// Human-readable detail.
        detail: String,
    },
    /// Destination exists and `replace_existing` is false — detected
    /// before the staged temp file is even created.
    DestinationConflict {
        /// Occupied destination.
        path: PathBuf,
    },
    /// A non-muted clip could not be lowered into the render graph —
    /// unresolvable anchor, rate mismatch reaching lowering, or a
    /// missing source. Lowering reports skips explicitly and a skipped
    /// clip is a refused render, never silent output.
    UnrenderableClip {
        /// The clip that produced no graph node.
        clip_id: ClipId,
        /// Lowering-reported reason.
        reason: String,
    },
    /// A comp-produced node could not be lowered, or an active comp
    /// could not be projected at all — the same explicit-skip rule:
    /// a failed comp node is a refused render, never silent output.
    UnrenderableComp {
        /// The comp whose node failed.
        comp_id: CompId,
        /// The failing node identity plus lowering-reported reason.
        detail: String,
    },
    /// Lowering produced no clip nodes at all — an all-muted or
    /// clip-free export publishes nothing, so it refuses early rather
    /// than emit a silent file that looks rendered.
    NothingToRender,
    /// The plugin-state recipe demands `Strict` quality but the
    /// supplied evidence is not exact-eligible (`BestEffort`,
    /// `Unsupported` or failed records present) — the offline
    /// export fails closed rather than claim exact reproduction
    /// (TIM-04).
    PluginStateQuality {
        /// Human-readable detail naming the failing evidence.
        detail: String,
    },
    /// An explicit offline transport event program is structurally
    /// invalid for this render — unknown or duplicated scope, a scope
    /// that did not lower to a chain-processor node, or a plan frame
    /// base that cannot represent this render clock. This is caller
    /// input rejection, distinct from a target-side install failure.
    InvalidTransportProgram {
        /// The offending program scope when one is known.
        processor: Option<ProcessorId>,
        /// Human-readable detail.
        detail: String,
    },
    /// The target node's control seam rejected installation of an
    /// otherwise valid offline transport event program, or the host
    /// supplied no control seam for a targeted node.
    TransportProgramInstall {
        /// Semantic chain processor that owns the target node.
        processor: ProcessorId,
        /// Human-readable detail.
        detail: String,
    },
    /// Seek/play staging for an installed offline transport event
    /// program is inconsistent with the target control seam — for
    /// example a bounded non-RT control queue rejects the required
    /// command. Rendering must fail closed rather than start from an
    /// inconsistent transport state.
    TransportProgramSeekPlay {
        /// Semantic chain processor that owns the target node.
        processor: ProcessorId,
        /// Human-readable detail.
        detail: String,
    },
    /// A host connection that presents real plugin control/state or an
    /// offline `Verified` capability has no scoped offline attestation
    /// for this render. Offline export fails closed rather than silently
    /// widening the evidence scope.
    OfflineAttestationMissing {
        /// Semantic chain processor that owns the target node.
        processor: ProcessorId,
        /// Human-readable detail.
        detail: String,
    },
    /// A scoped offline attestation is present but its status, plugin
    /// identity, capture provenance or scope geometry does not match the
    /// connection/export input.
    OfflineAttestationScope {
        /// Semantic chain processor that owns the target node.
        processor: ProcessorId,
        /// Human-readable detail.
        detail: String,
    },
    /// The transport/event program digest recomputed from the exact
    /// runtime export input differs from the attestation scope digest.
    OfflineTransportDigestMismatch {
        /// Semantic chain processor that owns the target node.
        processor: ProcessorId,
        /// Digest carried by the attestation scope.
        expected: String,
        /// Digest recomputed from runtime input.
        actual: String,
    },
    /// Semantic lowering or processor provisioning refused the
    /// build — the typed [`RoutingFault`] classification plus detail
    /// (missing port/source binding, unsupported format or channel
    /// map, plugin unavailable, offline capability mismatch, ...).
    /// The same fault taxonomy the realtime routing engine reports;
    /// never a silent skip or fake silence.
    RoutingLowering {
        /// The [`RoutingFault`] classification.
        fault: RoutingFault,
        /// Human-readable detail.
        detail: String,
    },
}

impl fmt::Display for PreflightError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingSource { clip_id, source_id } => {
                write!(f, "clip {clip_id} references missing source {source_id}")
            }
            Self::MissingAsset { asset_id } => write!(f, "missing asset {asset_id}"),
            Self::UnverifiedSource { source_id, state } => {
                write!(f, "source {source_id} is {state}, not verified")
            }
            Self::UnsupportedCodec { source_id, detail } => {
                write!(f, "source {source_id}: unsupported codec/format: {detail}")
            }
            Self::UnknownTail => write!(f, "render tail is unclassified"),
            Self::InvalidRange { detail } => write!(f, "invalid render range: {detail}"),
            Self::InsufficientCapability { detail } => {
                write!(f, "insufficient output capability: {detail}")
            }
            Self::InvalidBroadcastMetadata { detail } => {
                write!(f, "invalid broadcast metadata: {detail}")
            }
            Self::DestinationConflict { path } => {
                write!(f, "destination exists: {}", path.display())
            }
            Self::UnrenderableClip { clip_id, reason } => {
                write!(f, "clip {clip_id} could not be rendered: {reason}")
            }
            Self::UnrenderableComp { comp_id, detail } => {
                write!(f, "comp {comp_id} node could not be rendered: {detail}")
            }
            Self::NothingToRender => write!(f, "no clips to render"),
            Self::PluginStateQuality { detail } => {
                write!(f, "plugin state quality insufficient: {detail}")
            }
            Self::InvalidTransportProgram { processor, detail } => {
                if let Some(processor) = processor {
                    write!(f, "invalid transport program for {processor}: {detail}")
                } else {
                    write!(f, "invalid transport program: {detail}")
                }
            }
            Self::TransportProgramInstall { processor, detail } => {
                write!(
                    f,
                    "transport program install failed for {processor}: {detail}"
                )
            }
            Self::TransportProgramSeekPlay { processor, detail } => {
                write!(
                    f,
                    "transport seek/play staging failed for {processor}: {detail}"
                )
            }
            Self::OfflineAttestationMissing { processor, detail } => {
                write!(f, "missing offline attestation for {processor}: {detail}")
            }
            Self::OfflineAttestationScope { processor, detail } => {
                write!(
                    f,
                    "offline attestation scope mismatch for {processor}: {detail}"
                )
            }
            Self::OfflineTransportDigestMismatch {
                processor,
                expected,
                actual,
            } => {
                write!(
                    f,
                    "offline transport digest mismatch for {processor}: scope {expected}, runtime {actual}"
                )
            }
            Self::RoutingLowering { fault, detail } => {
                write!(
                    f,
                    "semantic lowering refused the export ({fault:?}): {detail}"
                )
            }
        }
    }
}

impl std::error::Error for PreflightError {}

/// A typed export failure with its stage evidence attached.
#[derive(Debug)]
#[non_exhaustive]
pub enum ExportError {
    /// An authored offline control did not reach a clean applied state.
    AuthoredControl {
        /// The affected attached processor.
        processor: ProcessorId,
        /// Scheduler or observation failure.
        detail: String,
    },
    /// Refused before output — capability, range, tail, source
    /// registration/state or destination policy.
    Preflight(PreflightError),
    /// Verified-source resolution/decode failed while preparing the
    /// render inputs.
    Resolve(ResolveError),
    /// Graph validation or compile failed.
    Graph {
        /// Underlying diagnostic.
        detail: String,
    },
    /// The sequential driver failed — one `RenderError` variant per
    /// ruviform pipeline stage.
    Render(RenderError),
    /// Refused by the live L1 master tail admission or final evidence gate.
    L1Tail(crate::export::L1TailExportError),
    /// Staging or scratch I/O failed before the driver ran.
    Io {
        /// Underlying diagnostic.
        detail: String,
    },
}

impl fmt::Display for ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Preflight(e) => write!(f, "{e}"),
            Self::Resolve(e) => write!(f, "source resolution failed: {e}"),
            Self::AuthoredControl { processor, detail } => {
                write!(
                    f,
                    "authored offline control for {processor} failed: {detail}"
                )
            }
            Self::Graph { detail } => write!(f, "graph validation failed: {detail}"),
            Self::Render(e) => write!(f, "{e}"),
            Self::L1Tail(e) => write!(f, "{e}"),
            Self::Io { detail } => write!(f, "I/O failure: {detail}"),
        }
    }
}

impl std::error::Error for ExportError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Preflight(e) => Some(e),
            Self::Resolve(e) => Some(e),
            Self::Render(e) => Some(e),
            Self::L1Tail(e) => Some(e),
            _ => None,
        }
    }
}

impl From<PreflightError> for ExportError {
    fn from(e: PreflightError) -> Self {
        Self::Preflight(e)
    }
}

impl From<ResolveError> for ExportError {
    fn from(e: ResolveError) -> Self {
        Self::Resolve(e)
    }
}

impl From<RenderError> for ExportError {
    fn from(e: RenderError) -> Self {
        Self::Render(e)
    }
}

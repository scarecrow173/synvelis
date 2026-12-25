//! Detached PCM handoff from one frozen post-fader bus. No destination,
//! bundle capability, publication, registration or Project edit.

pub mod onepole;
mod placement;

pub use placement::{
    BounceCopyError, BounceDestination, PreparedBounceCopy, prepare_bus_bounce_copy,
    prepare_bus_bounce_copy_with_onepole,
};

use std::{io::Cursor, path::PathBuf, sync::Arc};

use ruviform_audio::render::{PreparedRender, RenderSpec};
use ruviform_audio_core::SampleFormat;
use ruviform_graph::PortId;
use sha2::{Digest, Sha256};
use synvelis_player::{EngineConfig, routing_lower::SemanticLowered};
use synvelis_project::{
    BusId, BusKind, ContentDigest, MappingResolution, PortBinding, PortDirection, PortOwner,
    PortRole, ProjectId, ProjectRevision, SemanticPortId, StripId, StripOwner,
};

use super::{Completed, RunStop, Target, dispatch, failed, graph_failure, stems};
use crate::delivery::DeliveryRecipe;
use crate::dependency::{
    NAMED_BOUNCE_BACKEND, NAMED_BOUNCE_RENDERER, certified_named_bus_musical_controls,
    has_authored_bounce_controls,
};
use crate::job::{ExportJob, ExportStage};
use crate::recipe::{
    ClockDependency, DenormalMode, FrameInterval, OutputContract, OutputPortContract, PcmFormat,
    RecipeResolution, RenderBoundary, RenderPrecision, RenderRecipeV1, RendererProfile,
    ResolutionProvenance, TemporalDomain,
};
use crate::verify::check_f32_wav;
use crate::{
    ExportError, ExportRequest, NoExternalAssets, NoPluginStates, OfflineRenderSupport,
    PreflightError, RecipeEnvironment, RecipeKey, RecipeRequest, RenderSnapshot, SnapshotIds,
    TailPolicy, resolve_recipe,
};

/// Selection in engine frames, not device or source-asset frames.
#[derive(Clone, Copy, Debug)]
pub struct BounceRequest {
    /// Expected Project identity.
    pub project: ProjectId,
    /// Expected frozen Live revision.
    pub revision: ProjectRevision,
    /// Explicit non-master source bus.
    pub bus: BusId,
    /// Half-open interval. Preroll runs from zero.
    pub range: FrameInterval,
    /// Output engine sample rate; no implicit conversion.
    pub sample_rate: u32,
    /// Sequential render block limit.
    pub max_block: u32,
}

/// The exact bytes read back and compared to the emitted tap, with recipe
/// evidence. Holds neither a writable destination nor adoption authority.
pub struct SealedBounceAudio {
    bytes: Arc<[u8]>,
    evidence: BounceEvidence,
    state_manifest: Option<String>,
}

/// Identity of the frozen inputs, processing recipe and PCM.
#[derive(Debug)]
pub struct BounceEvidence {
    /// Project rendered.
    pub project: ProjectId,
    /// Live/Saved/tempo revisions and source-digest pins.
    pub snapshot: SnapshotIds,
    /// Source bus rendered.
    pub bus: BusId,
    /// Main post-fader semantic port resolved in the offline source map.
    pub port: SemanticPortId,
    /// Canonical processing recipe with the actual temporal contract.
    pub recipe: Box<RenderRecipeV1>,
    /// Recipe key, independent of the actual output hashes.
    pub recipe_key: RecipeKey,
    /// SHA-256 of the complete finalized WAV.
    pub wav_sha256: ContentDigest,
    /// SHA-256 of the frame-interleaved, little-endian f32 PCM bits.
    pub pcm_sha256: [u8; 32],
}

impl SealedBounceAudio {
    /// Immutable plugin-state manifest actually restored for this render, if any.
    #[must_use]
    pub fn onepole_manifest(&self) -> Option<&str> {
        self.state_manifest.as_deref()
    }

    /// Exact immutable bytes that passed independent decode.
    #[must_use]
    pub fn wav_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Render and byte identity, not an adoption receipt.
    #[must_use]
    pub const fn evidence(&self) -> &BounceEvidence {
        &self.evidence
    }
}

pub(super) struct TargetTap {
    #[cfg(test)]
    pub(super) measure_only: bool,
    bus: BusId,
    port: SemanticPortId,
    pub(super) strip: StripId,
    range: FrameInterval,
    wav_len: usize,
    restored: Option<Box<crate::PersistedPluginStateProjection>>,
}

fn capability(detail: impl Into<String>) -> RunStop {
    failed(
        ExportStage::Preflight,
        PreflightError::InsufficientCapability {
            detail: detail.into(),
        },
    )
}

fn check_snapshot(
    snapshot: &RenderSnapshot,
    request: BounceRequest,
    restored: bool,
) -> Result<(), RunStop> {
    let project = &snapshot.project;
    if request.project != project.project_id
        || request.revision != snapshot.ids.live_revision
        || snapshot.ids.tempo_revision != project.tempo_map.revision
        || snapshot.ids.source_digests.len() != project.sources.len()
        || !project
            .sources
            .iter()
            .all(|(id, source)| snapshot.ids.source_digests.get(id) == Some(&source.content_digest))
    {
        return Err(capability("bounce request does not match the frozen input"));
    }
    if !project.routing.processors.is_empty() && !restored {
        return Err(capability("bounce has no exact hosted processor state"));
    }
    if has_authored_bounce_controls(project)
        && !project
            .routing
            .buses
            .get(&request.bus)
            .is_some_and(|bus| certified_named_bus_musical_controls(project, bus.strip))
    {
        return Err(capability(
            "bounce has no exact automation or modulation execution for this scope",
        ));
    }
    if !project.comp.take_groups.is_empty() {
        return Err(capability("bounce has no exact comp-source recipe"));
    }
    // A Verified flag alone is not a strong content address. Check the
    // same SHA-256 is pinned at both layers; prepare measures the actual FD.
    for clip in project.clips.values().filter(|clip| !clip.muted) {
        let exact = project.sources.get(&clip.source_id).is_some_and(|source| {
            source.content_digest.parse::<ContentDigest>().is_ok()
                && project
                    .assets
                    .get(&source.asset_id)
                    .is_some_and(|asset| asset.digest == source.content_digest)
        });
        if !exact {
            return Err(capability(
                "bounce requires a strong source and matching asset pin",
            ));
        }
    }
    Ok(())
}

// Resolves a unique graph boundary; it does not attest processor state.
fn select_bus(
    snapshot: &RenderSnapshot,
    request: BounceRequest,
) -> Result<(ExportRequest, TargetTap), RunStop> {
    const MAX_WAV_BYTES: u64 = 8 * 1024 * 1024;
    const MAX_PROCESSED_FRAMES: u64 = 48_000 * 60 * 10;
    let routing = &snapshot.project.routing;
    let bus = routing
        .buses
        .get(&request.bus)
        .filter(|bus| bus.kind != BusKind::Master && bus.id == request.bus)
        .ok_or_else(|| capability("bounce requires an explicit non-master bus"))?;
    let strip = routing
        .strips
        .get(&bus.strip)
        .filter(|strip| strip.id == bus.strip && strip.owner == StripOwner::Bus(bus.id))
        .ok_or_else(|| capability("bounce bus does not own its strip"))?;
    let mut ports = strip.port_ids.iter().filter_map(|id| {
        routing.ports.get(id).filter(|port| {
            port.id == *id
                && port.owner == PortOwner::Strip(strip.id)
                && port.direction == PortDirection::Output
                && port.role == PortRole::Main
                && port.binding == PortBinding::Internal
        })
    });
    let port = ports
        .next()
        .ok_or_else(|| capability("bounce bus main output is not bound"))?;
    if ports.next().is_some() || routing.port_channel_count() != Some(port.channels) {
        return Err(capability("bounce requires one native-layout bus output"));
    }
    let channels = u16::try_from(port.channels)
        .map_err(|_| capability("bounce channel count is out of range"))?;
    let range = FrameInterval::new(request.range.start, request.range.end).map_err(|detail| {
        failed(
            ExportStage::Preflight,
            PreflightError::InvalidRange { detail },
        )
    })?;
    if range.end > MAX_PROCESSED_FRAMES {
        return Err(capability(
            "bounce preroll and range exceed the frame budget",
        ));
    }
    let export = ExportRequest {
        engine: EngineConfig {
            sample_rate: request.sample_rate,
            channels,
            block_frames: 0,
        },
        range_start: range.start,
        range_end: range.end,
        tail: Some(TailPolicy::None),
        preroll: range.start,
        destination: PathBuf::new(), // Detached dispatch never observes it.
        replace_existing: false,
        wire_format: SampleFormat::F32,
        inserts: Vec::new(),
        max_block: request.max_block,
        clip_support: OfflineRenderSupport::Verified,
        plugin_state: None,
    };
    let wav = DeliveryRecipe::default()
        .plan(&export)
        .map_err(|e| failed(ExportStage::Preflight, e))?;
    let wav_len = usize::try_from(wav.file_len)
        .ok()
        .filter(|_| wav.file_len <= MAX_WAV_BYTES)
        .ok_or_else(|| capability("bounce WAV exceeds the byte budget"))?;
    Ok((
        export,
        TargetTap {
            #[cfg(test)]
            measure_only: false,
            bus: bus.id,
            port: port.id,
            strip: strip.id,
            range,
            wav_len,
            restored: None,
        },
    ))
}

/// Prepare a detached WAV with the real sequential offline graph, verified
/// sources and its named native-layout bus tap. Built-ins only: selected
/// internal zero-delay bus Fader/Pan modulation is supported; hosted
/// processors, other authored controls and comps fail closed. The
/// caller must provide an already authorized snapshot media root.
///
/// # Errors
/// Wrong frozen input, unsupported or unknown recipe, cancellation, render
/// failure, or independent WAV/PCM mismatch. Never returns a partial receipt.
pub fn seal_bus_bounce(
    snapshot: &RenderSnapshot,
    request: BounceRequest,
    job: &ExportJob,
) -> Result<SealedBounceAudio, stems::StemError> {
    seal(snapshot, request, job, None)
}

fn seal(
    snapshot: &RenderSnapshot,
    request: BounceRequest,
    job: &ExportJob,
    restored: Option<(onepole::Host, crate::PersistedPluginStateProjection)>,
) -> Result<SealedBounceAudio, stems::StemError> {
    if job.cancel.is_cancelled() {
        return Err(stems::StemError::Cancelled("preflight"));
    }
    check_snapshot(snapshot, request, restored.is_some())?;
    let (export, mut tap) = select_bus(snapshot, request)?;
    let mut host = restored.map(|(host, projection)| {
        tap.restored = Some(Box::new(projection));
        host
    });
    match dispatch(
        snapshot,
        &export,
        &[],
        None,
        Target::Bounce(tap),
        job,
        host.as_mut()
            .map(|h| h as &mut dyn synvelis_player::ProcessorHost),
    )? {
        Completed::Bounce(result) => Ok(*result),
        _ => Err(graph_failure("unexpected non-bounce receipt").into()),
    }
}

impl TargetTap {
    // Bind the exact sink to the producer in this generation's source map,
    // not merely a similarly positioned port or the master output.
    pub(super) fn check_lowered(
        &self,
        lowered: &SemanticLowered,
        ports: &[PortId],
    ) -> Result<(), RunStop> {
        let [tap] = ports else {
            return Err(graph_failure("missing unique bounce boundary"));
        };
        let Some(MappingResolution::Resolved(expected)) = lowered.source_map.ports.get(&self.port)
        else {
            return Err(capability(
                "bounce main output has no offline source-map binding",
            ));
        };
        let mut edges = lowered
            .spec
            .connections()
            .iter()
            .filter(|c| c.to().port == *tap);
        if !edges
            .next()
            .is_some_and(|c| c.from() == *expected && c.channel_map().is_none())
            || edges.next().is_some()
        {
            return Err(capability(
                "bounce boundary differs from the offline source map",
            ));
        }
        Ok(())
    }
}

fn resolve(
    snapshot: &RenderSnapshot,
    tap: &TargetTap,
    request: &ExportRequest,
    latency: u64,
) -> Result<(Box<RenderRecipeV1>, RecipeKey), RunStop> {
    let channels = u32::from(request.engine.channels);
    let mut profile = b"synvelis/offline-post-fader-bounce/v1\0".to_vec();
    profile.extend_from_slice(&request.max_block.to_le_bytes());
    let resolution = resolve_recipe(&RecipeRequest {
        project: &snapshot.project,
        boundary: RenderBoundary::new(vec![tap.port]),
        temporal: TemporalDomain {
            sample_rate_hz: request.engine.sample_rate,
            channels,
            format: PcmFormat::F32,
            interval: tap.range,
            preroll_frames: request.preroll,
            warmup_frames: 0,
            tail_frames: 0,
            lookahead_frames: latency,
            pdc_frames: latency,
            clock: ClockDependency::None,
            loop_region: None,
            seek_boundaries: Vec::new(),
        },
        renderer: RendererProfile {
            renderer_id: NAMED_BOUNCE_RENDERER.into(),
            renderer_version: env!("CARGO_PKG_VERSION").into(),
            compatibility_profile: ContentDigest::sha256(&profile),
            precision: RenderPrecision::F32,
            backend: NAMED_BOUNCE_BACKEND.into(),
            seed: 0,
            denormal_mode: DenormalMode::Preserve,
        },
        output: OutputContract {
            ports: vec![OutputPortContract {
                port: tap.port,
                channels,
                format: PcmFormat::F32,
            }],
        },
        environment: &RecipeEnvironment {
            plugin_states: tap
                .restored
                .as_deref()
                .map_or(&NoPluginStates as &dyn crate::PluginStateProbe, |p| p),
            external_assets: &NoExternalAssets,
        },
        branch: None,
        provenance: ResolutionProvenance {
            live_revision: Some(snapshot.ids.live_revision.0),
            ..ResolutionProvenance::default()
        },
        project_schema_version: synvelis_project::SCHEMA_VERSION,
        render_input_schema_version: synvelis_project::RENDER_INPUT_SCHEMA_VERSION,
    });
    match resolution {
        RecipeResolution::Resolved { recipe, key, .. } => Ok((recipe, key)),
        RecipeResolution::Unknown { dependencies } => Err(capability(format!(
            "unknown bounce dependencies: {dependencies:?}"
        ))),
        RecipeResolution::Unsupported { reason } => {
            Err(capability(format!("unsupported bounce recipe: {reason:?}")))
        }
    }
}

fn output_error(stage: ExportStage, error: &ruviform_media_io::Error) -> RunStop {
    failed(
        stage,
        ExportError::Io {
            detail: error.to_string(),
        },
    )
}

pub(super) fn seal_tap(
    snapshot: &RenderSnapshot,
    tap: &TargetTap,
    prepared: PreparedRender,
    spec: &RenderSpec,
    ports: &[PortId],
    request: &ExportRequest,
    job: &ExportJob,
) -> Result<SealedBounceAudio, RunStop> {
    let (recipe, recipe_key) = resolve(snapshot, tap, request, prepared.total_latency())?;
    let CapturedTap { bytes, pcm_sha256 } = capture_tap(tap, prepared, spec, ports, request, job)?;
    let wav_sha256 = ContentDigest::sha256(&bytes);
    Ok(SealedBounceAudio {
        bytes,
        state_manifest: tap
            .restored
            .as_deref()
            .and_then(crate::PersistedPluginStateProjection::manifest_name)
            .map(str::to_owned),
        evidence: BounceEvidence {
            project: snapshot.project.project_id,
            snapshot: snapshot.ids.clone(),
            bus: tap.bus,
            port: tap.port,
            recipe,
            recipe_key,
            wav_sha256,
            pcm_sha256,
        },
    })
}

// Raw bytes independently re-read against the PCM emitted by this one graph run.
// No binding, recipe or authority to create a SealedBounceAudio/Project edit.
pub(super) struct CapturedTap {
    pub(super) bytes: Arc<[u8]>,
    pcm_sha256: [u8; 32],
}

pub(super) fn capture_tap(
    tap: &TargetTap,
    prepared: PreparedRender,
    spec: &RenderSpec,
    ports: &[PortId],
    request: &ExportRequest,
    job: &ExportJob,
) -> Result<CapturedTap, RunStop> {
    if job.cancel.is_cancelled() {
        return Err(RunStop::Cancelled { phase: "output" });
    }
    let cursor = Cursor::new(vec![0_u8; tap.wav_len].into_boxed_slice());
    let output =
        stems::Output::memory(cursor, spec).map_err(|e| output_error(ExportStage::Output, &e))?;
    let frame_count = tap.range.end - tap.range.start;
    let frames =
        usize::try_from(frame_count).map_err(|_| graph_failure("bounce frame overflow"))?;
    let mut group = stems::Group {
        common: spec,
        outputs: vec![output],
        first_tap_pcm: Some(
            (0..request.engine.channels)
                .map(|_| Vec::with_capacity(frames))
                .collect(),
        ),
    };
    let facts = stems::render_group(prepared, &mut group, ports, request, job)?;
    if facts.frames_emitted != frame_count
        || facts.range_start != tap.range.start
        || facts.range_end_with_tail != tap.range.end
    {
        return Err(graph_failure(
            "bounce rendered interval does not match the request",
        ));
    }
    if job.cancel.is_cancelled() {
        return Err(RunStop::Cancelled { phase: "finalize" });
    }
    let pcm = group
        .first_tap_pcm
        .take()
        .ok_or_else(|| graph_failure("missing bounce PCM"))?;
    let output = group
        .outputs
        .pop()
        .ok_or_else(|| graph_failure("missing bounce output"))?;
    let bytes: Arc<[u8]> = output
        .finish(|stage, error| output_error(stage, &error))?
        .into_inner()
        .into();
    if job.cancel.is_cancelled() {
        return Err(RunStop::Cancelled { phase: "verify" });
    }
    check_f32_wav(Arc::clone(&bytes), &facts, &pcm)
        .map_err(|e| output_error(ExportStage::Verify, &e))?;
    let mut hash = Sha256::new();
    for frame in 0..frames {
        for channel in &pcm {
            hash.update(channel[frame].to_bits().to_le_bytes());
        }
    }
    let pcm_sha256 = hash.finalize().into();
    if job.cancel.is_cancelled() {
        return Err(RunStop::Cancelled { phase: "verify" });
    }
    Ok(CapturedTap { bytes, pcm_sha256 })
}

#[cfg(test)]
mod pdc_probe;

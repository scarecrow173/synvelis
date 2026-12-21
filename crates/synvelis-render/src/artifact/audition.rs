//! Read-only admission of an existing exact, local render into an audition.
//! The actual decode runs again on the exact bytes used to make the PCM.

use synvelis_project::{
    Project, render_input::RenderBranchTarget, snapshot::ContentDigest, variant::BranchRevisionRef,
};

use super::publish::decode_audition_blob;
use super::{
    ArtifactStore, BranchArtifactProjection, BranchRenderCoverage, BranchRenderProjectionRequest,
    CodecClass, IntendedUse, RenderArtifactId, TrustScope, port_digest, resolve_branch_render_view,
    verify_manifest,
};
use crate::recipe::{ClockDependency, OutputPortContract, PcmFormat, RecipeResolution};

/// Maximum decoded frames in one prepared comparison side (ten seconds).
pub const AUDITION_MAX_FRAMES: usize = 480_000;
const MAX_WAVE_BYTES: u64 = 4_000_000;

/// Verified render bytes projected into two canonical audio planes.
/// This is not an output receipt; it exposes no branch label or gain.
pub struct VerifiedAuditionPcm {
    artifact: RenderArtifactId,
    planes: [Vec<f32>; 2],
}

impl VerifiedAuditionPcm {
    /// Manifest identity of the selected, verified artifact.
    #[must_use]
    pub const fn artifact(&self) -> RenderArtifactId {
        self.artifact
    }

    /// The decoded immutable stereo data.
    #[must_use]
    pub fn planes(&self) -> [&[f32]; 2] {
        self.planes.each_ref().map(Vec::as_slice)
    }
}

/// Refusal does not produce zero PCM, a preview fallback, or a valid receipt.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AuditionArtifactError {
    /// Not an exact, bounded, local 48 kHz stereo comparison window.
    UnsupportedWindow,
    /// The comparison's ordered branch/authority is no longer current.
    Stale,
    /// Missing, inaccessible, inexact, or otherwise unproven render.
    Unavailable,
    /// Decoded or hashed bytes no longer match the accepted artifact.
    MaterialChanged,
}

/// Re-resolve both comparison branches using one exact temporal/layout
/// request, then verify and decode the same immutable bytes used for audition.
/// This conservative first admission only accepts full-window, uncompensated
/// local PCM WAVs without loop, seek, tail or an external render clock.
///
/// # Errors
/// Unsupported window, stale comparison branch, unavailable exact artifacts,
/// or a mismatch during read-back and independent decode.
pub fn read_verified_audition_pair(
    live: &Project,
    branches: [(RenderBranchTarget<'_>, &BranchRevisionRef); 2],
    store: &dyn ArtifactStore,
    request: &BranchRenderProjectionRequest<'_>,
) -> Result<[VerifiedAuditionPcm; 2], AuditionArtifactError> {
    let geometry = &request.temporal;
    let frames = request
        .requested_span
        .end
        .checked_sub(request.requested_span.start)
        .and_then(|n| usize::try_from(n).ok())
        .filter(|frames| (1..=AUDITION_MAX_FRAMES).contains(frames))
        .ok_or(AuditionArtifactError::UnsupportedWindow)?;
    let [port] = request.required_ports.as_slice() else {
        return Err(AuditionArtifactError::UnsupportedWindow);
    };
    if request.intended_use != IntendedUse::Exact
        || request.trust_scope != TrustScope::Local
        || geometry.sample_rate_hz != 48_000
        || geometry.channels != 2
        || geometry.format != PcmFormat::F32
        || geometry.interval != request.requested_span
        || geometry.clock != ClockDependency::None
        || geometry.loop_region.is_some()
        || !geometry.seek_boundaries.is_empty()
        || [
            geometry.preroll_frames,
            geometry.warmup_frames,
            geometry.tail_frames,
            geometry.lookahead_frames,
            geometry.pdc_frames,
        ]
        .iter()
        .any(|f| *f != 0)
        || port.channels != 2
        || port.format != PcmFormat::F32
        || request.output.ports != request.required_ports
    {
        return Err(AuditionArtifactError::UnsupportedWindow);
    }

    let [left, right] = branches;
    Ok([
        read_verified_side(live, left, store, request, frames, port)?,
        read_verified_side(live, right, store, request, frames, port)?,
    ])
}

fn read_verified_side(
    live: &Project,
    (target, pin): (RenderBranchTarget<'_>, &BranchRevisionRef),
    store: &dyn ArtifactStore,
    request: &BranchRenderProjectionRequest<'_>,
    frames: usize,
    port: &OutputPortContract,
) -> Result<VerifiedAuditionPcm, AuditionArtifactError> {
    let geometry = &request.temporal;
    let view = resolve_branch_render_view(live, target, store, request)
        .map_err(|_| AuditionArtifactError::Unavailable)?;
    if view.authority.variant_set != pin.variant_set
        || view.authority.branch != pin.branch
        || view.authority.branch_revision != pin.revision
    {
        return Err(AuditionArtifactError::Stale);
    }
    let RecipeResolution::Resolved { key, recipe, .. } = view.recipe else {
        return Err(AuditionArtifactError::Unavailable);
    };
    if recipe
        .target
        .branch
        .as_ref()
        .map(|target| target.scope_digest)
        != Some(pin.content_digest)
    {
        return Err(AuditionArtifactError::Stale);
    }
    let BranchArtifactProjection::Evaluated {
        coverage: BranchRenderCoverage::Exact { artifact },
        ..
    } = view.artifact
    else {
        return Err(AuditionArtifactError::Unavailable);
    };
    let raw = store
        .read_manifest(&artifact)
        .map_err(|_| AuditionArtifactError::Unavailable)?
        .ok_or(AuditionArtifactError::Unavailable)?;
    let m = verify_manifest(&artifact, &raw).map_err(|_| AuditionArtifactError::MaterialChanged)?;
    let [m_port] = m.ports.as_slice() else {
        return Err(AuditionArtifactError::UnsupportedWindow);
    };
    if store.is_quarantined(&artifact)
        || m.recipe_key != key
        || m.temporal != *geometry
        || m.frame_count
            != u64::try_from(frames).map_err(|_| AuditionArtifactError::UnsupportedWindow)?
        || m_port.port != port.port
        || m_port.channels != 2
        || m_port.channel_offset != 0
        || m_port.format != PcmFormat::F32
        || m.cut_frames != 0
        || m.latency_frames != 0
        || m.byte_len > MAX_WAVE_BYTES
        || m.trust.is_some()
        || m.codec.container != "wav"
        || m.codec.codec != "pcm"
        || m.codec.class != CodecClass::Lossless
    {
        return Err(AuditionArtifactError::UnsupportedWindow);
    }
    let blob = store
        .read_blob(&m.content_digest)
        .map_err(|_| AuditionArtifactError::Unavailable)?
        .ok_or(AuditionArtifactError::Unavailable)?;
    if u64::try_from(blob.len()).ok() != Some(m.byte_len)
        || ContentDigest::sha256(&blob) != m.content_digest
    {
        return Err(AuditionArtifactError::MaterialChanged);
    }
    let decoded = decode_audition_blob(&blob, m.frame_count)
        .map_err(|_| AuditionArtifactError::MaterialChanged)?;
    if decoded.container != "wav"
        || decoded.codec != "pcm"
        || decoded.sample_rate_hz != 48_000
        || decoded.channels != 2
        || decoded.frames != m.frame_count
        || decoded.planes.len() != 2
        || decoded
            .planes
            .iter()
            .any(|plane| plane.len() != frames || plane.iter().any(|s| !s.is_finite()))
        || port_digest(&decoded.planes, 0, 2) != m_port.digest
    {
        return Err(AuditionArtifactError::MaterialChanged);
    }
    let planes = decoded
        .planes
        .try_into()
        .map_err(|_| AuditionArtifactError::MaterialChanged)?;
    Ok(VerifiedAuditionPcm { artifact, planes })
}

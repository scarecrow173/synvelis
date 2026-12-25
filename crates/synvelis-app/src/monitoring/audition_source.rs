//! Bounded preparation of one selected, explicitly supplied A/B monitor source.
//! Preparation does not queue a route, acknowledge a callback or open a device.

use ruviform_audio_core::{AudioFormat, ChannelLayout, SampleFormat};
use sha2::{Digest, Sha256};
use synvelis_player::{
    MonitorRunReport, monitor_engine::audition::MatchedAudition,
    monitor_rt::output::MonitorAuditionPermit,
};
use synvelis_project::{
    ClockEpochId, ContentDigest, ProjectController, ProjectId, ProjectRevision,
    controller::ProjectRevisionLease,
    variant::{
        BranchRevisionRef, CompareSide, ComparisonSession, SignalAlignment,
        match_audition::{MatchKey, MatchUnavailable, MonitorPcm, MonitorWindow},
    },
};

/// Hard bound on one prepared stereo source window (ten seconds at 48 kHz).
pub const AUDITION_MAX_FRAMES: usize = 480_000;

/// Read-only material supplied by the trusted render owner, not by an
/// action/JSON caller. The render owner validates the artifact and its branch
/// before issuing this value; the digest below then binds its exact PCM.
pub struct TrustedAuditionPcm<'a> {
    /// Originating project.
    pub project: ProjectId,
    /// Originating branch, revision and pinned scope digest.
    pub branch: &'a BranchRevisionRef,
    /// Originating live revision.
    pub revision: ProjectRevision,
    /// Clock epoch the render owner asserted for this aligned monitor span.
    pub clock: ClockEpochId,
    /// Exact aligned content span and representation.
    pub window: MonitorWindow,
    /// Exact verified render-artifact identity, not a label or recipe alone.
    pub render: ContentDigest,
    /// Exact canonical F32 plane digest from the render owner.
    pub pcm_sha256: [u8; 32],
    /// Borrowed immutable left/right canonical PCM.
    pub stereo: [&'a [f32]; 2],
}

/// Explicit non-RT source request. Alignment is evidence supplied by the
/// trusted owner, distinct from the selected compare policy.
pub struct AuditionSourceRequest<'a> {
    /// The immutable comparison session from the authoritative owner.
    pub comparison: &'a ComparisonSession,
    /// Exact prepared content window.
    pub window: MonitorWindow,
    /// Explicit currently negotiated device clock; no clock is inferred.
    pub clock: ClockEpochId,
    /// Independent alignment result for the canonical planes.
    pub alignment: SignalAlignment,
    /// Explicit selection in the ordered pair, never the adopted branch by default.
    pub side: CompareSide,
}

/// Source preparation refusal. None are an applied or zero-dB state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuditionSourceRefusal {
    /// The dedicated sink, rolling session, or verifiable bundle comparison is unavailable.
    Unavailable,
    /// Clock, project, revision, or ordered branch pins differ.
    Stale,
    /// The requested format/span cannot be prepared without conversion.
    UnsupportedWindow,
    /// Canonical decoded samples differ from the trusted render-owner digest.
    MaterialChanged,
    /// The existing level-matching engine refused this evidence.
    Match(MatchUnavailable),
}

/// Stable content identity: stereo planar F32, absolute start and length,
/// then the raw little-endian bits of left samples followed by right samples.
///
/// # Errors
/// Refuses unsupported rate/layout, range, sizes, budget or non-finite data.
pub fn canonical_audition_pcm_sha256(
    window: MonitorWindow,
    stereo: [&[f32]; 2],
) -> Result<[u8; 32], AuditionSourceRefusal> {
    let start = validate_window(window)?;
    if stereo
        .iter()
        .any(|plane| plane.len() != window.frames || plane.iter().any(|sample| !sample.is_finite()))
    {
        return Err(AuditionSourceRefusal::UnsupportedWindow);
    }
    let frames =
        u64::try_from(window.frames).map_err(|_| AuditionSourceRefusal::UnsupportedWindow)?;
    let mut hash = Sha256::new();
    hash.update(b"synvelis/audition-pcm/f32-stereo-48000/v1\0");
    hash.update(start.to_le_bytes());
    hash.update(frames.to_le_bytes());
    for plane in stereo {
        for sample in plane {
            hash.update(sample.to_bits().to_le_bytes());
        }
    }
    Ok(hash.finalize().into())
}

fn validate_window(window: MonitorWindow) -> Result<u64, AuditionSourceRefusal> {
    let refused = AuditionSourceRefusal::UnsupportedWindow;
    let frames = u64::try_from(window.frames).map_err(|_| refused)?;
    if window.layout != ChannelLayout::Stereo
        || window.rate.get() != 48_000
        || !(1..=AUDITION_MAX_FRAMES).contains(&window.frames)
    {
        return Err(refused);
    }
    window
        .start
        .filter(|start| start.checked_add(frames).is_some())
        .ok_or(refused)
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Context {
    pub(super) project: ProjectId,
    pub(super) revision: ProjectRevision,
    pub(super) clock: ClockEpochId,
    pub(super) format: AudioFormat,
}

/// The selected attenuated planes and their original pins. Immutable,
/// non-persistent and **not** a queued/rendered receipt. It deliberately has
/// no Serialize/Debug or view-facing branch labels, side, levels or gains.
pub struct PreparedAuditionSource {
    context: Context,
    key: MatchKey,
    renders: [ContentDigest; 2],
    original_pcm: [[u8; 32]; 2],
    stereo: [Vec<f32>; 2],
    output_lifetime: Option<MonitorAuditionPermit>,
    project_lifetime: Option<ProjectRevisionLease>,
    selection_lifetime: Option<MonitorAuditionPermit>,
}

impl PreparedAuditionSource {
    pub(super) fn bind_app_lifetimes(
        mut self,
        output: MonitorAuditionPermit,
        project: ProjectRevisionLease,
    ) -> Self {
        self.output_lifetime = Some(output);
        self.project_lifetime = Some(project);
        self
    }

    pub(super) fn bind_selection_lifetime(mut self, selection: MonitorAuditionPermit) -> Self {
        self.selection_lifetime = Some(selection);
        self
    }

    pub(super) fn queue_lifetimes(
        &self,
        controller: &ProjectController,
    ) -> Option<([MonitorAuditionPermit; 2], ProjectRevisionLease)> {
        let output = self.output_lifetime.as_ref()?;
        let project = self.project_lifetime.as_ref()?;
        let selection = self.selection_lifetime.as_ref()?;
        (output.is_live() && selection.is_live() && controller.owns_revision_lease(project))
            .then(|| ([output.clone(), selection.clone()], project.clone()))
    }

    /// The exact content window (not the native/output stream clock).
    #[must_use]
    pub const fn window(&self) -> MonitorWindow {
        self.key.window
    }

    /// Owned-source plane borrow for the trusted monitor driver. This
    /// is not master/capture PCM and does not tell whether it was heard.
    #[must_use]
    pub fn monitor_planes(&self) -> [&[f32]; 2] {
        self.stereo.each_ref().map(Vec::as_slice)
    }

    /// Check a fresh authority/material observation before a later queue.
    /// App-prepared sources must still belong to their original negotiated
    /// monitor output and rolling lifetime, and any explicit selection must
    /// remain live. This check does not establish Project ownership or a
    /// callback/device receipt.
    #[must_use]
    pub fn matches_preparation(
        &self,
        live: &MatchKey,
        project: ProjectId,
        clock: ClockEpochId,
        format: AudioFormat,
        renders: [ContentDigest; 2],
        original_pcm: [[u8; 32]; 2],
    ) -> bool {
        self.output_lifetime
            .as_ref()
            .is_none_or(MonitorAuditionPermit::is_live)
            && self
                .project_lifetime
                .as_ref()
                .is_none_or(ProjectRevisionLease::is_live)
            && self
                .selection_lifetime
                .as_ref()
                .is_none_or(MonitorAuditionPermit::is_live)
            && self.context
                == (Context {
                    project,
                    revision: live.revision,
                    clock,
                    format,
                })
            && self.key == *live
            && self.renders == renders
            && self.original_pcm == original_pcm
    }
}

pub(super) fn prepare_source(
    context: Context,
    key: MatchKey,
    sides: &[TrustedAuditionPcm<'_>; 2],
    side: CompareSide,
    alignment: SignalAlignment,
) -> Result<PreparedAuditionSource, AuditionSourceRefusal> {
    let start = validate_window(key.window)?;
    if key.revision != context.revision {
        return Err(AuditionSourceRefusal::Stale);
    }
    if context.format.sample_rate != key.window.rate
        || context.format.layout != key.window.layout
        || context.format.sample_format != SampleFormat::F32
    {
        return Err(AuditionSourceRefusal::UnsupportedWindow);
    }
    let mut digests = [[0_u8; 32]; 2];
    for (index, input) in sides.iter().enumerate() {
        if input.project != context.project
            || input.branch != &key.branches[index]
            || input.revision != key.revision
            || input.clock != context.clock
        {
            return Err(AuditionSourceRefusal::Stale);
        }
        if input.window != key.window {
            return Err(AuditionSourceRefusal::UnsupportedWindow);
        }
        let digest = canonical_audition_pcm_sha256(input.window, input.stereo)?;
        if digest != input.pcm_sha256 {
            return Err(AuditionSourceRefusal::MaterialChanged);
        }
        digests[index] = digest;
    }
    let widened: [[Vec<f64>; 2]; 2] = std::array::from_fn(|ix| {
        sides[ix]
            .stereo
            .map(|plane| plane.iter().copied().map(f64::from).collect())
    });
    let channels = widened
        .each_ref()
        .map(|side| side.each_ref().map(Vec::as_slice));
    let inputs = std::array::from_fn(|ix| MonitorPcm {
        branch: sides[ix].branch,
        revision: sides[ix].revision,
        window: sides[ix].window,
        channels: &channels[ix],
    });
    let mut audition = MatchedAudition::default();
    let proof = audition
        .request(key.clone(), side)
        .measure(&inputs, alignment, 257)
        .map_err(AuditionSourceRefusal::Match)?;
    let selected = usize::from(side == CompareSide::Right);
    let frames =
        u64::try_from(key.window.frames).map_err(|_| AuditionSourceRefusal::UnsupportedWindow)?;
    let mut report = MonitorRunReport {
        frames,
        playback: Vec::new(),
        monitor: sides[selected]
            .stereo
            .into_iter()
            .map(<[f32]>::to_vec)
            .collect(),
    };
    if !audition.apply(proof, &key, side, start, &mut report) {
        return Err(AuditionSourceRefusal::Match(MatchUnavailable::Stale));
    }
    let stereo = report
        .monitor
        .try_into()
        .map_err(|_| AuditionSourceRefusal::UnsupportedWindow)?;
    Ok(PreparedAuditionSource {
        context,
        key,
        renders: sides.each_ref().map(|source| source.render),
        original_pcm: digests,
        stereo,
        output_lifetime: None,
        project_lifetime: None,
        selection_lifetime: None,
    })
}

#[cfg(test)]
#[path = "audition_source/tests.rs"]
mod tests;

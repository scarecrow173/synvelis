//! Bind read-only, verified render artifacts to the App audition owner.
//! This entry does not render or publish an artifact, operate a device,
//! or accept a caller-provided fingerprint in lieu of readback.

use std::path::Path;

use ruviform_audio_core::ChannelLayout;
use synvelis_player::monitor_rt::output::MonitorAuditionPermit;
use synvelis_project::{
    ProjectId, ProjectRevision,
    render_input::RenderBranchTarget,
    variant::{BranchRevisionRef, DirectoryBranchContentStore, SignalAlignment},
};
use synvelis_render::artifact::{
    ArtifactStore, BranchRenderProjectionRequest,
    audition::{AuditionArtifactError, VerifiedAuditionPcm, read_verified_audition_pair},
};

use super::audition_source::{
    AuditionSourceRefusal, AuditionSourceRequest, PreparedAuditionSource, TrustedAuditionPcm,
    canonical_audition_pcm_sha256,
};
use crate::SynvelisApp;
use synvelis_project::ClockEpochId;
use synvelis_project::variant::match_audition::MonitorWindow;

impl SynvelisApp {
    /// Admit the two currently pinned, exact render artifacts into the
    /// selected monitor source. The input is a trusted local artifact service
    /// and the renderer's common request, never an arbitrary path/PCM buffer
    /// from a UI command. No names, raw artifact PCM, or measurements go to
    /// the presentation layer. This does not start or acknowledge playback.
    ///
    /// # Errors
    /// An unsupported or changed pair, stale comparison/selection, failed
    /// artifact readback, or the ordinary monitor source refusals.
    pub fn prepare_verified_render_audition(
        &self,
        request: &AuditionSourceRequest<'_>,
        render: &BranchRenderProjectionRequest<'_>,
        artifacts: &dyn ArtifactStore,
        selection: MonitorAuditionPermit,
    ) -> Result<PreparedAuditionSource, AuditionSourceRefusal> {
        let controller = self.workspace.session().controller();
        if !selection.is_live()
            || controller.live_revision() != request.comparison.pinned_context.project_revision
            || controller.live_revision() != render.live_revision
        {
            return Err(AuditionSourceRefusal::Stale);
        }
        let span = render.requested_span;
        if request.window.start != Some(span.start)
            || span.end.checked_sub(span.start) != u64::try_from(request.window.frames).ok()
            || request.window.rate.get() != 48_000
            || request.window.layout != ChannelLayout::Stereo
            || request.alignment != SignalAlignment::Aligned
        {
            return Err(AuditionSourceRefusal::UnsupportedWindow);
        }
        let root = self
            .bundle_path
            .as_deref()
            .ok_or(AuditionSourceRefusal::Unavailable)?;
        let content = DirectoryBranchContentStore::for_bundle(Path::new(root));
        let branches = [&request.comparison.left, &request.comparison.right].map(|pin| {
            (
                RenderBranchTarget {
                    variant_set: pin.variant_set,
                    branch: pin.branch,
                    store: &content,
                },
                pin,
            )
        });
        let [left, right] = read_verified_audition_pair(
            controller.live(),
            branches,
            artifacts,
            render,
        )
        .map_err(|e| match e {
            AuditionArtifactError::UnsupportedWindow => AuditionSourceRefusal::UnsupportedWindow,
            AuditionArtifactError::Unavailable => AuditionSourceRefusal::Unavailable,
            AuditionArtifactError::Stale => AuditionSourceRefusal::Stale,
            AuditionArtifactError::MaterialChanged => AuditionSourceRefusal::MaterialChanged,
        })?;
        let materials = [
            trusted_pcm(
                &left,
                branches[0].1,
                controller.live().project_id,
                controller.live_revision(),
                request.clock,
                request.window,
            )?,
            trusted_pcm(
                &right,
                branches[1].1,
                controller.live().project_id,
                controller.live_revision(),
                request.clock,
                request.window,
            )?,
        ];
        self.prepare_selected_monitor_audition(request, &materials, selection)
    }
}

fn trusted_pcm<'a>(
    decoded: &'a VerifiedAuditionPcm,
    branch: &'a BranchRevisionRef,
    project: ProjectId,
    revision: ProjectRevision,
    clock: ClockEpochId,
    window: MonitorWindow,
) -> Result<TrustedAuditionPcm<'a>, AuditionSourceRefusal> {
    let stereo = decoded.planes();
    Ok(TrustedAuditionPcm {
        project,
        branch,
        revision,
        clock,
        window,
        render: decoded.artifact().digest(),
        pcm_sha256: canonical_audition_pcm_sha256(window, stereo)?,
        stereo,
    })
}

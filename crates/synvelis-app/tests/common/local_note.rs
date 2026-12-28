//! Only the setup host provisions a proposal, task, grant and control
//! permit. No test supplies an approval or controls the writer directly.

use std::sync::Arc;

use synvelis_app::SynvelisApp;
use synvelis_gateway::*;
use synvelis_project::{
    MusicalTick, ProjectOp, SourceId, controller::ProjectBaselineIdentity, placement::TimeAnchor,
};
use synvelis_workspace::gateway_ui::GatewayNoteReview;

use super::fixture::{TASK, edit, grant, open_project, prepare_note, review_gateway};

pub(super) struct Evidence {
    pub(super) gate: Arc<CommitGate<MutexFence, ProjectBaselineIdentity>>,
    pub(super) proposals: Arc<ProposalStore>,
    pub(super) proposal: ProposalRef,
    pub(super) source: SourceId,
    pub(super) root: tempfile::TempDir,
    #[cfg(feature = "gpui-test")]
    pub(super) clock: Arc<ManualClock>,
    #[cfg(feature = "gpui-test")]
    pub(super) credential: String,
    #[cfg(feature = "gpui-test")]
    pub(super) other: u64,
    #[cfg(feature = "gpui-test")]
    pub(super) snapshots: Arc<MemorySnapshotSource>,
}

pub(super) fn provision() -> (SynvelisApp, GatewayNoteReview, Evidence) {
    provision_with_reviewer_ttl(None)
}

pub(super) fn provision_with_reviewer_ttl(
    ttl_ms: Option<u64>,
) -> (SynvelisApp, GatewayNoteReview, Evidence) {
    let root = tempfile::tempdir_in(synvelis_test_support::test_tmp_dir()).unwrap();
    let (mut app, source) = open_project(
        &root.path().join("project"),
        ruviform_ui::BackendReport::available("gpui", ruviform_ui_gpui::version().to_owned()),
    );
    let session = app.workspace_mut().session_mut();
    let mut clip = session.project().clips.values().next().unwrap().clone();
    let other = *session
        .project()
        .midi_sources
        .keys()
        .find(|&&id| id != source)
        .unwrap();
    clip.placement.anchor = TimeAnchor::Musical(MusicalTick::new(3840));
    edit(
        session,
        ProjectOp::AddClip {
            lane_id: clip.lane_id,
            source_id: other,
            placement: clip.placement,
            playback: clip.playback,
        },
    );
    app.project_save().unwrap();
    app.project_reload().unwrap();
    let session = app.workspace().session();
    let clock = Arc::new(ManualClock::new(PolicyInstant::new(1_000)));
    let agent = LocalCliAdapter::new(
        AdapterId::new(7),
        Box::new(MemoryCliSessionStore::new()),
        clock.clone(),
    )
    .caller_delegated("note-agent")
    .unwrap();
    let reviewer = Principal::new(PrincipalKind::Human, "reviewer").unwrap();
    let snapshots = Arc::new(MemorySnapshotSource::new());
    let (mut ui, gate) = review_gateway(
        session,
        root.path(),
        &clock,
        agent.clone(),
        snapshots.clone(),
    );
    let credential = ui
        .issue_connection(PermitSpec {
            channel: McpChannel::Control,
            principal: reviewer.clone(),
            project: session.project().project_id,
            task: None,
            grant: None,
            ttl_ms,
        })
        .unwrap()
        .secret;
    gate.issue_task(&AuthorizedTask {
        task: TaskRef::new(TASK).unwrap(),
        principal: agent.principal().clone(),
        project: session.project().project_id,
        activation: Activation::UserIssued,
        validity: Validity::default(),
    })
    .unwrap();
    gate.issue_grant(&grant(session, source, &agent, &reviewer))
        .unwrap();
    let (surface, _) = prepare_note(session, &mut ui, &agent, source, 67);
    #[cfg(feature = "gpui-test")]
    let (other, _) = prepare_note(session, &mut ui, &agent, source, 71);
    let proposals = ui.proposals().clone();
    let proposal = ui.surface(surface).unwrap().proposal().clone();
    let review = ui
        .bind_note_review(gate.clone(), surface, AdapterId::new(8), &credential)
        .unwrap();
    (
        app,
        review,
        Evidence {
            gate,
            proposals,
            proposal,
            source,
            root,
            #[cfg(feature = "gpui-test")]
            clock,
            #[cfg(feature = "gpui-test")]
            credential,
            #[cfg(feature = "gpui-test")]
            other,
            #[cfg(feature = "gpui-test")]
            snapshots,
        },
    )
}

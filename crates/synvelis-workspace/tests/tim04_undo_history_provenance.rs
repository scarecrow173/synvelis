//! TIM-04 undo/history provenance additive session surface.
//!
//! The session keeps the existing `undo() -> bool` / `redo() -> bool`
//! contract and engine notification semantics while exposing controller
//! provenance read-only. No runtime restoration receipt is synthesized.

use synvelis_project::controller::history_provenance::ManifestCorrelation;
use synvelis_project::{
    CounterIdGenerator, Project, ProjectController, ProjectId, ProjectOp, ProjectRevision,
};
use synvelis_workspace::ProjectSession;

fn fresh_session() -> ProjectSession {
    ProjectSession::new(ProjectController::new(
        Project::new(ProjectId::new(0x128), "tim04-provenance"),
        Box::new(CounterIdGenerator::new(1)),
    ))
}

fn apply(session: &mut ProjectSession, op: ProjectOp) -> ProjectRevision {
    let revision = session.revision();
    session.apply(op, revision).expect("fixture apply")
}

#[test]
fn undo_redo_keep_bool_and_notifications_while_provenance_is_additive() {
    let mut session = fresh_session();
    assert_eq!(session.engine().graph_builds(), 0);
    assert!(!session.redo().expect("empty redo"));
    assert_eq!(session.engine().graph_builds(), 0);
    assert!(matches!(
        session.live_content_provenance().manifest_correlation(),
        ManifestCorrelation::Unsaved
    ));

    apply(&mut session, ProjectOp::AddTrack { name: "a".into() });
    assert_eq!(session.engine().graph_builds(), 1);
    assert_eq!(
        session.live_content_provenance().content_revision(),
        ProjectRevision(1)
    );

    let undone: bool = session.undo().expect("undo");
    assert!(undone, "undo keeps the existing boolean success contract");
    assert_eq!(session.revision(), ProjectRevision(2));
    assert_eq!(session.engine().graph_builds(), 2);
    assert_eq!(
        session.live_content_provenance().content_revision(),
        ProjectRevision(0),
        "provenance follows the restored content, not the undo event revision"
    );
    assert_eq!(session.history_content_provenance().count(), 1);

    let redone: bool = session.redo().expect("redo");
    assert!(redone, "redo keeps the existing boolean success contract");
    assert_eq!(session.revision(), ProjectRevision(3));
    assert_eq!(session.engine().graph_builds(), 3);
    assert_eq!(
        session.live_content_provenance().content_revision(),
        ProjectRevision(1)
    );

    assert!(session.undo().expect("undo"));
    assert!(session.redo().expect("redo"));
    while session.undo().expect("undo") {}
    let before = session.engine().graph_builds();
    assert!(!session.undo().expect("empty undo"), "empty undo is false");
    assert_eq!(
        session.engine().graph_builds(),
        before,
        "empty undo/redo must not notify the engine"
    );
}

#[test]
fn session_provenance_matches_controller_model_without_runtime_claims() {
    let mut session = fresh_session();
    apply(&mut session, ProjectOp::AddTrack { name: "a".into() });
    apply(&mut session, ProjectOp::AddTrack { name: "b".into() });

    let history: Vec<_> = session.history_content_provenance().collect();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].content_revision(), ProjectRevision(0));
    assert_eq!(history[1].content_revision(), ProjectRevision(1));
    assert!(
        history
            .iter()
            .all(|entry| matches!(entry.manifest_correlation(), ManifestCorrelation::Unsaved))
    );

    let live = session.live_content_provenance();
    assert_eq!(live.content_revision(), ProjectRevision(2));
    assert!(live.saved_state().is_none());
    assert!(matches!(
        live.manifest_correlation(),
        ManifestCorrelation::Unsaved
    ));
}

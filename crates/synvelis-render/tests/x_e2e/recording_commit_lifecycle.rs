//! RCD-02: attempted implicit adoption must not reserve manifest identities
//! when the finalized audio's Project session is still Open.
use super::*;
use synvelis_recording::commit::{CommitError, prepare_manifest};

fn open_finalized(
    controller: &mut ProjectController,
    root: &Path,
    lanes: &[LaneId],
    epoch: ClockEpochId,
) -> (StagingArea, RecordingSessionId) {
    let (session, cfgs) = open_session(controller, lanes, epoch);
    let (area, report) = record_and_finalize(
        controller,
        root,
        session,
        &cfgs,
        normal_req(lanes, epoch, 960),
        epoch,
        40_000,
    );
    assert!(report.refs[0].1.is_ok());
    (area, session)
}

#[test]
fn x_04_implicit_open_session_commit_does_not_reserve_and_can_retry_after_close() {
    let root = scratch("x04-open-implicit-recording-commit");
    let media = root.join("media");
    let (mut controller, lanes, epoch) = controller_with(1);
    let (area, session) = open_finalized(&mut controller, &root.join("staging"), &lanes, epoch);
    let (publication, report) = publish_recorded(&area, &media).unwrap();
    let original = &report.published[0];
    let pcm = fs::read(&original.blob).unwrap();
    let original_project = controller.live().clone();
    let revision = controller.live_revision();
    let next_id = controller.peek_raw_id();
    let rejected = commit_session_with_publication(&mut controller, &area, &publication);
    assert_eq!(controller.live(), &original_project);
    assert_eq!(controller.live_revision(), revision);
    assert!(
        read_commit_manifest(&area).unwrap().is_none(),
        "rejected implicit commit must not reserve a manifest"
    );
    assert_eq!(controller.peek_raw_id(), next_id);
    assert!(matches!(
        rejected,
        Err(CommitError::Project(
            synvelis_project::Error::IllegalTransition(_)
        ))
    ));
    assert_eq!(fs::read(&original.blob).unwrap(), pcm);

    rop(
        &mut controller,
        RecordingOp::CloseSession {
            session_id: session,
        },
    );
    let committed = commit_session_with_publication(&mut controller, &area, &publication).unwrap();
    assert!(matches!(committed.outcome, CommitOutcome::Applied { .. }));
    assert_eq!(committed.sources_committed, 1);
    assert_eq!(committed.takes_committed, 1);
    assert_eq!(committed.clips_committed, 1);
    assert_eq!(fs::read(&original.blob).unwrap(), pcm);
}

#[test]
fn x_04_explicit_open_session_reservation_is_retained_until_close() {
    let root = scratch("x04-open-explicit-recording-reservation");
    let media = root.join("media");
    let (mut controller, lanes, epoch) = controller_with(1);
    let (area, session) = open_finalized(&mut controller, &root.join("staging"), &lanes, epoch);
    let (publication, report) = publish_recorded(&area, &media).unwrap();
    assert_eq!(report.published.len(), 1);
    let reserved = prepare_manifest(&mut controller, &area).unwrap().manifest;
    let reserved_bytes = fs::read(synvelis_recording::commit::commit_manifest_path(&area)).unwrap();
    let next_id = controller.peek_raw_id();
    let before = controller.live().clone();
    let rejected = commit_session_with_publication(&mut controller, &area, &publication).unwrap();
    assert!(matches!(rejected.outcome, CommitOutcome::Failed { .. }));
    assert_eq!(rejected.content_hash, reserved.identity.content_hash);
    assert_eq!(controller.live(), &before);
    assert_eq!(controller.peek_raw_id(), next_id);
    assert_eq!(
        fs::read(synvelis_recording::commit::commit_manifest_path(&area)).unwrap(),
        reserved_bytes
    );

    rop(
        &mut controller,
        RecordingOp::CloseSession {
            session_id: session,
        },
    );
    let committed = commit_session_with_publication(&mut controller, &area, &publication).unwrap();
    assert!(matches!(committed.outcome, CommitOutcome::Applied { .. }));
    assert_eq!(committed.content_hash, reserved.identity.content_hash);
    assert_eq!(controller.peek_raw_id(), next_id);
}

//! Ordinary recording publication must remain scoped to the actual media
//! and staging directories observed by the held recording lease.
use super::*;

#[test]
fn x_04_recording_publication_rejects_moved_media_root_until_exact_republication() {
    let root = scratch("x04-publication-moved-media-root");
    let media = root.join("media");
    let retired_media = root.join("old-media");
    let (mut controller, lanes, epoch) = controller_with(1);
    let (area, _session) =
        stage_complete_recording(&mut controller, &root.join("staging"), &lanes, epoch);
    let (old, report) = publish_recorded(&area, &media).unwrap();
    let original = &report.published[0];
    let original_pcm = fs::read(&original.blob).unwrap();
    assert!(old.covers_media_root(&media));

    // A normal directory move followed by creating the replacement
    // directory leaves the open writer lease attached to the old store.
    // The replacement lacks the published bytes.
    fs::rename(&media, &retired_media).unwrap();
    fs::create_dir(&media).unwrap();
    assert!(!original.blob.exists());
    assert_eq!(
        fs::read(retired_media.join(original.blob.strip_prefix(&media).unwrap())).unwrap(),
        original_pcm
    );
    assert_recording_publication_scope_refused(&mut controller, &area, &old);
    assert!(!old.covers_media_root(&media));
    drop(old);

    let (new, repaired) = publish_recorded(&area, &media).unwrap();
    assert_eq!(repaired.reused.len(), 1);
    assert_eq!(repaired.reused[0].digest, original.digest);
    assert_eq!(fs::read(&repaired.reused[0].blob).unwrap(), original_pcm);
    let committed = commit_session_with_publication(&mut controller, &area, &new).unwrap();
    assert!(matches!(committed.outcome, CommitOutcome::Applied { .. }));
    assert_eq!(controller.live().sources.len(), 1);
    assert_eq!(
        controller
            .live()
            .sources
            .values()
            .next()
            .unwrap()
            .content_digest,
        original.digest
    );
}

#[test]
fn x_04_recording_publication_rejects_recreated_stage_of_equal_capture_identity() {
    let root = scratch("x04-publication-recreated-stage");
    let media = root.join("media");
    let staging = root.join("staging");
    let held_stage = root.join("retired-session");
    let (mut first, lanes, epoch) = controller_with(1);
    let (area, first_session) = stage_complete_recording(&mut first, &staging, &lanes, epoch);
    let (old, report) = publish_recorded(&area, &media).unwrap();
    let original = &report.published[0];
    fs::rename(&area.session_dir, &held_stage).unwrap();

    // Independent actual capture with the same deterministic allocator
    // and raw data can recreate the exact textual pathname and receipt
    // identities, but it is not the same observed staging object.
    let (mut next, lanes, epoch) = controller_with(1);
    let (replacement, next_session) = stage_complete_recording(&mut next, &staging, &lanes, epoch);
    assert_eq!(first_session, next_session);
    assert_eq!(replacement.session_dir, area.session_dir);
    let (fresh, current) = publish_recorded(&replacement, &media).unwrap();
    assert_eq!(current.published[0].digest, original.digest);
    assert_eq!(current.published[0].raw_digest, original.raw_digest);

    assert_recording_publication_scope_refused(&mut next, &replacement, &old);
    let committed = commit_session_with_publication(&mut next, &replacement, &fresh).unwrap();
    assert!(matches!(committed.outcome, CommitOutcome::Applied { .. }));
    assert_eq!(next.live().sources.len(), 1);
    assert_eq!(first.live().sources.len(), 0);
}

#[test]
fn x_04_recording_publication_rejects_recreated_sha_namespace_until_republication() {
    let root = scratch("x04-publication-recreated-sha-namespace");
    let media = root.join("media");
    let sha_namespace = media.join("blobs").join("sha256");
    let retired = root.join("retired-sha256");
    let (mut controller, lanes, epoch) = controller_with(1);
    let (area, _session) =
        stage_complete_recording(&mut controller, &root.join("staging"), &lanes, epoch);
    let (old, report) = publish_recorded(&area, &media).unwrap();
    let original = &report.published[0];
    let original_pcm = fs::read(&original.blob).unwrap();

    // The existing Media Root and stage remain the same live directory
    // objects, but the actual canonical namespace has been moved.
    fs::rename(&sha_namespace, &retired).unwrap();
    fs::create_dir(&sha_namespace).unwrap();
    assert!(!original.blob.exists());
    assert_eq!(
        fs::read(retired.join(original.blob.file_name().unwrap())).unwrap(),
        original_pcm
    );
    assert!(old.covers_media_root(&media));
    assert_recording_publication_scope_refused(&mut controller, &area, &old);
    drop(old);

    let (fresh, repaired) = publish_recorded(&area, &media).unwrap();
    assert_eq!(repaired.reused.len(), 1);
    assert_eq!(repaired.reused[0].digest, original.digest);
    assert_eq!(fs::read(&repaired.reused[0].blob).unwrap(), original_pcm);
    let committed = commit_session_with_publication(&mut controller, &area, &fresh).unwrap();
    assert!(matches!(committed.outcome, CommitOutcome::Applied { .. }));
    assert_eq!(controller.live().sources.len(), 1);
}

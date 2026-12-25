//! Exact, read-only qualification of a stopped ordinary reservation for
//! explicit retirement. The actual recorder owner supplies the directory
//! handle it acquired when this capture was created. This never removes
//! files, writes a marker, prepares a missing reservation, or adopts PCM.

use std::io::Read;

use ruviform_io_file::{
    FileErrorKind,
    rooted::{FollowMode, RelativePath, RootedDir},
};
use synvelis_project::{ContentDigest, store::recording_reservations::RetiredRecordingReservation};

use super::{
    AssetId, COMMIT_MANIFEST_FILE, COMMIT_MARKER_FILE, CaptureSegmentId, ClipId, CommitError,
    CommitMode, CommitPayload, CommitReceipt, CommitStatus, DigestScheme, FinalizeOutcome, Project,
    ProjectController, ReceiptStage, RecordingCommitManifest, RecordingPassId, RecordingSessionId,
    SessionState, SourceId, StagingArea, StopReason, TakeId, build_payload_in_mode,
    check_clip_consistency, check_manifest_header, commit_receipt, commit_status, count_new_ids,
    fingerprint, io_err, require_ordinary_stage,
};

const MAX_RESERVATION_DOCUMENT: u64 = 8 * 1024 * 1024;

fn refused(reason: impl std::fmt::Display) -> CommitError {
    CommitError::Manifest(format!(
        "recording reservation retirement refused: {reason}"
    ))
}

fn document(root: &RootedDir, name: &str) -> Result<Option<Vec<u8>>, CommitError> {
    let relative = RelativePath::new(name).map_err(refused)?;
    let file = match root.open_regular(&relative, FollowMode::NoFollow) {
        Ok(file) => file,
        Err(error) if error.kind() == FileErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(refused(error)),
    };
    let mut bytes = Vec::new();
    file.take(MAX_RESERVATION_DOCUMENT + 1)
        .read_to_end(&mut bytes)
        .map_err(io_err("read reservation evidence"))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_RESERVATION_DOCUMENT {
        return Err(refused("reservation document exceeds read budget"));
    }
    Ok(Some(bytes))
}

fn require_same_stage(area: &StagingArea, held: &RootedDir) -> Result<(), CommitError> {
    let current = RootedDir::open(&area.session_dir).map_err(refused)?;
    if current.dir_identity().map_err(refused)? != held.dir_identity().map_err(refused)? {
        return Err(refused("owned stage directory changed"));
    }
    let bytes =
        document(held, "manifest.json")?.ok_or_else(|| refused("missing stage manifest"))?;
    let observed: crate::StagingManifest = serde_json::from_slice(&bytes).map_err(refused)?;
    if observed != area.manifest {
        return Err(refused("owned stage manifest changed"));
    }
    Ok(())
}

fn reserved_ids(payload: &CommitPayload) -> Result<Vec<u128>, CommitError> {
    let mut ids = Vec::new();
    for pass in &payload.passes {
        ids.push(RecordingPassId::from_tagged(&pass.id)?.raw());
    }
    for stream in &payload.streams {
        ids.push(AssetId::from_tagged(&stream.asset_id)?.raw());
        ids.push(SourceId::from_tagged(&stream.source_id)?.raw());
        for segment in &stream.segments {
            ids.push(CaptureSegmentId::from_tagged(&segment.id)?.raw());
        }
        for take in &stream.takes {
            ids.push(TakeId::from_tagged(&take.id)?.raw());
        }
        for clip in &stream.clips {
            ids.push(ClipId::from_tagged(&clip.id)?.raw());
        }
        if let Some(layer) = &stream.layer {
            ids.push(layer.lane_id.raw());
        }
    }
    if ids.len() != count_new_ids(payload) {
        return Err(refused("reservation ID inventory mismatch"));
    }
    Ok(ids)
}

// A canonical publication may legitimately have occurred after an old raw
// reservation. The raw identity remains proven by the same finalized ref;
// do not require the abandoned manifest to be rewritten to cancel it.
fn match_payload(
    project: &Project,
    area: &StagingArea,
    session_id: RecordingSessionId,
    reserved: &CommitPayload,
) -> Result<(), CommitError> {
    let (mut probe, _) =
        build_payload_in_mode(project, area, session_id, &mut || 0, CommitMode::Ordinary)?;
    for stream in &mut probe.streams {
        if let Some(old) = reserved
            .streams
            .iter()
            .find(|old| old.stream_index == stream.stream_index)
            && old.digest_scheme == DigestScheme::IntegrityFold
            && stream.raw_digest.as_deref() == Some(old.digest.as_str())
        {
            stream.digest.clone_from(&old.digest);
        }
    }
    if fingerprint(reserved) != fingerprint(&probe) {
        return Err(refused(
            "reservation no longer matches finalized capture evidence",
        ));
    }
    check_clip_consistency(reserved)?;
    Ok(())
}

fn require_retained_raw(held: &RootedDir, payload: &CommitPayload) -> Result<(), CommitError> {
    for stream in &payload.streams {
        let expected = stream
            .verified_sha256
            .as_deref()
            .ok_or_else(|| refused("reserved capture has no verified raw SHA-256"))?;
        let relative = RelativePath::new(&stream.media).map_err(refused)?;
        let mut file = held
            .open_regular(&relative, FollowMode::NoFollow)
            .map_err(refused)?
            .into_file();
        if file
            .metadata()
            .map_err(io_err("stat retained recording"))?
            .len()
            != stream.media_byte_len
        {
            return Err(refused(
                "retained recording size differs from finalized evidence",
            ));
        }
        let digest = crate::writer::verified_prefix_sha256_reader(&mut file, stream.media_byte_len)
            .map_err(refused)?;
        if digest != expected
            || file
                .metadata()
                .map_err(io_err("restat retained recording"))?
                .len()
                != stream.media_byte_len
        {
            return Err(refused("retained recording SHA-256 or size changed"));
        }
    }
    Ok(())
}

fn require_reserved_journal(
    receipt: &CommitReceipt,
    payload: &CommitPayload,
) -> Result<(), CommitError> {
    if receipt.stage != ReceiptStage::Reserved || receipt.marker_outcome.is_some() {
        return Err(refused("commit receipt is not marker-free Reserved"));
    }
    for stream in &payload.streams {
        if !receipt.journal_finalize.iter().any(|evidence| {
            evidence.stream_index == stream.stream_index
                && evidence.finalized_present
                && evidence.finalize_record == Some(FinalizeOutcome::Complete)
                && evidence.journal_stop == Some(StopReason::CleanEnd)
        }) {
            return Err(refused("reserved stream has incomplete journal evidence"));
        }
    }
    Ok(())
}

/// Observe the exact nonempty unapplied reservation in an owned stopped
/// ordinary capture. This is a claim for the explicit retirement
/// boundary, not proof of cancellation or authorization to delete PCM.
/// The caller must witness the stopped worker and all selected Project
/// roots. No new reservation or marker is created.
///
/// # Errors
/// Unowned/replaced stage, invalid or applied reservation, missing or
/// inconsistent receipt/media references, malformed or colliding IDs.
pub fn inspect_recording_reservation(
    controller: &ProjectController,
    area: &StagingArea,
    held: &RootedDir,
) -> Result<RetiredRecordingReservation, CommitError> {
    require_ordinary_stage(area, "native reservation retirement is unsupported")?;
    require_same_stage(area, held)?;
    let session_id = RecordingSessionId::from_tagged(&area.manifest.session_id)?;
    let bytes =
        document(held, COMMIT_MANIFEST_FILE)?.ok_or_else(|| refused("no explicit reservation"))?;
    if document(held, COMMIT_MARKER_FILE)?.is_some() {
        return Err(refused("a commit marker already exists"));
    }
    let manifest: RecordingCommitManifest = serde_json::from_slice(&bytes).map_err(refused)?;
    check_manifest_header(&manifest, session_id, None, area)?;
    if manifest.payload.session_id != area.manifest.session_id
        || manifest.payload.streams.is_empty()
        || commit_status(
            controller.live(),
            session_id,
            &manifest.identity.content_hash,
        ) != CommitStatus::NotApplied
    {
        return Err(refused("reservation is empty, foreign, or already applied"));
    }
    let project = controller.live();
    if !project
        .recording
        .sessions
        .get(&session_id)
        .is_some_and(|session| {
            matches!(
                session.state,
                SessionState::Open | SessionState::Closed | SessionState::Finalized
            )
        })
    {
        return Err(refused("no corresponding Project recording session"));
    }
    let receipt = commit_receipt(
        project,
        area,
        controller.saved().map(|saved| saved.revision),
    )?;
    require_reserved_journal(&receipt, &manifest.payload)?;
    match_payload(project, area, session_id, &manifest.payload)?;
    require_retained_raw(held, &manifest.payload)?;
    let ids = reserved_ids(&manifest.payload)?;
    if ids
        .iter()
        .any(|id| *id >= controller.peek_raw_id() || project.contains_issued_raw_id(*id))
    {
        return Err(refused(
            "reservation IDs are not unused allocations of the selected controller",
        ));
    }
    // Reobserve the real held stage and exact bytes after the path-based
    // finalized/journal validation. An unrelated external writer is not
    // made a cooperating owner by this check.
    require_same_stage(area, held)?;
    if document(held, COMMIT_MANIFEST_FILE)?.as_ref() != Some(&bytes)
        || document(held, COMMIT_MARKER_FILE)?.is_some()
    {
        return Err(refused("reservation changed during observation"));
    }
    Ok(RetiredRecordingReservation::new(
        session_id,
        manifest.identity.content_hash,
        ContentDigest::sha256(&bytes),
        ids,
    )?)
}

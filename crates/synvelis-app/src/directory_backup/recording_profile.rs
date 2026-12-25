//! Fixed Saved ordinary aligned recording profile. An external staging or
//! recovery directory, raw journal, uncommitted stream, `NativeOnly`, Punch or
//! derived recording is not authenticated by a Project backup.

use super::*;
use synvelis_project::{CaptureStreamId, CompRegistry, SourceId, SourceState, TakeState};

/// Cache only facts already verified from the digest-bound canonical source
/// in the same rooted backup plan. Historical bodies still check every range.
#[derive(Default)]
pub(super) struct Verifier {
    frames: BTreeMap<String, u64>,
}

fn invalid() -> Failure {
    Failure::new("invalid-finalized-recording-profile")
}

fn unsupported() -> Failure {
    Failure::new("unsupported-project-profile")
}

impl Verifier {
    pub(super) fn verify_snapshot(
        &mut self,
        root: &RootedDir,
        project: &Project,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        let recording = &project.recording;
        if recording.sessions.is_empty()
            || !recording.midi_takes.is_empty()
            || !recording.native_recordings.is_empty()
            || !recording.punch_handle_recordings.is_empty()
            || !recording.native_derivations.is_empty()
            || project.comp != CompRegistry::default()
            || recording
                .sessions
                .values()
                .any(|s| s.state != SessionState::Finalized)
        {
            return Err(unsupported());
        }
        // The planner has already resolved this Saved body through SnapshotResolver,
        // including Project reference and watermark validation.
        if !recording
            .sessions
            .keys()
            .eq(recording.applied_commits.keys())
        {
            return Err(invalid());
        }
        let mut source_streams = BTreeMap::<SourceId, CaptureStreamId>::new();
        let mut used_passes = BTreeSet::new();
        let mut used_streams = BTreeSet::new();
        let mut used_segments = BTreeSet::new();
        let mut used_takes = BTreeSet::new();
        for (session_id, applied) in &recording.applied_commits {
            interrupted(cancelled)?;
            let sources: BTreeSet<_> = applied.source_ids.iter().copied().collect();
            let takes: BTreeSet<_> = applied.take_ids.iter().copied().collect();
            // The manifest hash is preserved as the idempotency identity.
            // The external journal and manifest are not part of this proof.
            if sources.is_empty()
                || takes.is_empty()
                || sources.len() != applied.source_ids.len()
                || takes.len() != applied.take_ids.len()
                || !lower_hex(&applied.content_hash, 16)
                || applied
                    .clip_ids
                    .iter()
                    .copied()
                    .collect::<BTreeSet<_>>()
                    .len()
                    != applied.clip_ids.len()
            {
                return Err(invalid());
            }
            let mut take_sources = BTreeSet::new();
            for id in takes {
                let take = recording.takes.get(&id).ok_or_else(invalid)?;
                if take.session_id != *session_id
                    || take.state != TakeState::Verified
                    || !used_takes.insert(id)
                    || source_streams
                        .insert(take.source_id, take.stream_id)
                        .is_some_and(|old| old != take.stream_id)
                {
                    return Err(invalid());
                }
                take_sources.insert(take.source_id);
                used_passes.insert(take.pass_id);
                used_streams.insert(take.stream_id);
                for seg in &take.segment_ids {
                    if !used_segments.insert(*seg) {
                        return Err(invalid());
                    }
                }
            }
            if take_sources != sources {
                return Err(invalid());
            }
        }
        // A session can become Finalized despite a Partial/faulted stream
        // being left in the registry; that is not a complete saved profile.
        if used_takes.len() != recording.takes.len()
            || used_segments.len() != recording.segments.len()
            || used_passes.len() != recording.passes.len()
            || used_streams.len() != recording.streams.len()
            || source_streams.len() != used_streams.len()
        {
            return Err(unsupported());
        }
        self.verify_sources(root, project, &source_streams, cancelled)
    }

    fn verify_sources(
        &mut self,
        root: &RootedDir,
        project: &Project,
        sources: &BTreeMap<SourceId, CaptureStreamId>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        let mut ranges = BTreeMap::<SourceId, Vec<(u64, u64)>>::new();
        for segment in project.recording.segments.values() {
            let start =
                u64::try_from(segment.source_range.start().value()).map_err(|_| invalid())?;
            let end = u64::try_from(segment.source_range.end().value()).map_err(|_| invalid())?;
            let session_len = segment
                .session_range
                .end()
                .value()
                .checked_sub(segment.session_range.start().value());
            if segment.session_range.start().value() < 0
                || end <= start
                || session_len.and_then(|len| u64::try_from(len).ok()) != Some(end - start)
                || sources.get(&segment.source_id) != Some(&segment.stream_id)
            {
                return Err(invalid());
            }
            ranges
                .entry(segment.source_id)
                .or_default()
                .push((start, end));
        }
        for id in sources.keys() {
            interrupted(cancelled)?;
            let source = project.sources.get(id).ok_or_else(invalid)?;
            let asset = project.assets.get(&source.asset_id).ok_or_else(invalid)?;
            if source.state < SourceState::Committed || source.content_digest != asset.digest {
                return Err(invalid());
            }
            let digest = &source.content_digest;
            let hex = digest
                .strip_prefix("sha256:")
                .filter(|value| lower_hex(value, 64))
                .ok_or_else(unsupported)?;
            let frames = if let Some(frames) = self.frames.get(digest) {
                *frames
            } else {
                let file = regular(root, &format!("media/blobs/sha256/{hex}"))?;
                let size = file.info().byte_len.ok_or_else(invalid)?;
                let frames = synvelis_player::resolver::verify_finalized_recording_wav(
                    file.into_file(),
                    size,
                    digest,
                    cancelled,
                )
                .map_err(|error| {
                    if matches!(error, synvelis_player::ResolveError::Cancelled) {
                        Failure::new("cancelled")
                    } else {
                        invalid()
                    }
                })?;
                self.frames.insert(digest.clone(), frames);
                frames
            };
            let segments = ranges.get_mut(id).ok_or_else(invalid)?;
            segments.sort_unstable();
            let mut cursor = 0;
            for &(start, end) in segments.iter() {
                if start != cursor || end > frames {
                    return Err(invalid());
                }
                cursor = end;
            }
            if cursor != frames {
                return Err(invalid());
            }
            // Later clip edits may change authored placement/window or
            // delete initial clips; the immutable commit ID list is not
            // a promise those clips still exist. Validate live windows.
            for clip in project.clips.values().filter(|clip| clip.source_id == *id) {
                let range = clip.playback.source_region;
                if range.start().value() < 0
                    || u64::try_from(range.end().value()).map_err(|_| invalid())? > frames
                {
                    return Err(invalid());
                }
            }
        }
        Ok(())
    }
}

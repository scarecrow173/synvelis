//! Fixed Saved recordings. Only the selected bundle's canonical media
//! can prove a committed capture, never an external journal or stage.

use super::*;
use synvelis_player::resolver::{FinalizedRecordingWav, inspect_finalized_recording_wav};
use synvelis_project::{
    AppliedRecordingCommit, AssetId, CaptureSegment, CaptureSegmentId, CaptureStreamId,
    CompRegistry, RecordingPassId, RecordingSessionId, SourceId, SourceState, TakeId, TakeState,
    native_recording_data::{NativeRecording, NativeRecordingStatus},
};

/// Cache only facts already verified from the digest-bound canonical source
/// in the same rooted backup plan. Historical bodies still check every range.
#[derive(Default)]
pub(super) struct Verifier {
    wavs: BTreeMap<String, FinalizedRecordingWav>,
    commits: BTreeMap<RecordingSessionId, CommitProof>,
}

/// A session is applied once. The ordered media and retained roles are
/// immutable even when the user later edits or removes placed clips.
#[derive(PartialEq, Eq)]
struct CommitProof {
    applied: AppliedRecordingCommit,
    media: Vec<(AssetId, String)>,
    punch_provenance: Option<String>,
}

/// Ordinary segments cover the whole source. Punch segments describe only
/// the Body, and native streams have no segments. Their receipts instead
/// bind all retained samples, including any actual pre/post handles.
enum Extent<'a> {
    Aligned {
        stream: CaptureStreamId,
        ranges: Vec<(u64, u64)>,
    },
    Retained {
        frames: u64,
        sample_rate: u32,
        channels: usize,
        raw_sha256: &'a str,
    },
}

fn invalid() -> Failure {
    Failure::new("invalid-finalized-recording-profile")
}

fn unsupported() -> Failure {
    Failure::new("unsupported-project-profile")
}

fn segment_range(segment: &CaptureSegment) -> Result<(u64, u64)> {
    let start = u64::try_from(segment.source_range.start().value()).map_err(|_| invalid())?;
    let end = u64::try_from(segment.source_range.end().value()).map_err(|_| invalid())?;
    let session_len = segment
        .session_range
        .end()
        .frames_since(segment.session_range.start())
        .map_err(|_| invalid())?;
    if segment.session_range.start().value() < 0
        || end <= start
        || u64::try_from(session_len).ok() != Some(end - start)
    {
        return Err(invalid());
    }
    Ok((start, end))
}

impl Extent<'_> {
    fn verify(self, wav: &FinalizedRecordingWav) -> Result<()> {
        match self {
            Self::Aligned { mut ranges, .. } => {
                ranges.sort_unstable();
                let mut cursor = 0;
                for (start, end) in ranges {
                    if start != cursor || end > wav.frames {
                        return Err(invalid());
                    }
                    cursor = end;
                }
                if cursor != wav.frames {
                    return Err(invalid());
                }
            }
            Self::Retained {
                frames,
                sample_rate,
                channels,
                raw_sha256,
            } => {
                if wav.frames != frames
                    || wav.sample_rate != sample_rate
                    || usize::try_from(wav.channels).ok() != Some(channels)
                    || wav.raw_sha256 != raw_sha256
                {
                    return Err(invalid());
                }
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct Coverage<'a> {
    extents: BTreeMap<SourceId, Extent<'a>>,
    passes: BTreeSet<RecordingPassId>,
    streams: BTreeSet<CaptureStreamId>,
    segments: BTreeSet<CaptureSegmentId>,
    takes: BTreeSet<TakeId>,
}

impl<'a> Coverage<'a> {
    fn add_native(&mut self, native: &'a NativeRecording) -> Result<()> {
        // The Project validator binds ordered observations, owners and
        // canonical digests to this exact applied transaction.
        self.passes.insert(native.pass_id);
        for stream in &native.streams {
            let observed = &stream.observation;
            if observed.status != NativeRecordingStatus::Complete {
                return Err(unsupported());
            }
            let id = stream.source_id.ok_or_else(invalid)?;
            let retained = Extent::Retained {
                frames: observed.frames,
                sample_rate: observed.sample_rate,
                channels: observed.channel_map.len(),
                raw_sha256: &observed.raw_sha256,
            };
            if self.extents.insert(id, retained).is_some()
                || !self.streams.insert(observed.stream_id)
            {
                return Err(invalid());
            }
        }
        Ok(())
    }

    fn add_aligned(
        &mut self,
        recording: &RecordingRegistry,
        session_id: RecordingSessionId,
        applied: &AppliedRecordingCommit,
    ) -> Result<()> {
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
            if take.session_id != session_id
                || take.state != TakeState::Verified
                || !self.takes.insert(id)
            {
                return Err(invalid());
            }
            let Extent::Aligned { stream, ranges } = self
                .extents
                .entry(take.source_id)
                .or_insert_with(|| Extent::Aligned {
                    stream: take.stream_id,
                    ranges: Vec::new(),
                })
            else {
                return Err(invalid());
            };
            if *stream != take.stream_id {
                return Err(invalid());
            }
            take_sources.insert(take.source_id);
            self.passes.insert(take.pass_id);
            self.streams.insert(take.stream_id);
            for seg in &take.segment_ids {
                if !self.segments.insert(*seg) {
                    return Err(invalid());
                }
                ranges.push(segment_range(&recording.segments[seg])?);
            }
        }
        if take_sources != sources {
            return Err(invalid());
        }
        Ok(())
    }
}

impl Verifier {
    pub(super) fn verify_snapshot(
        &mut self,
        root: &RootedDir,
        project: &Project,
        ledger: Option<&RecordingRetirementLedger>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        let recording = &project.recording;
        if recording.sessions.is_empty()
            || !recording.midi_takes.is_empty()
            || !recording.native_derivations.is_empty()
            || (!recording.applied_commits.is_empty() && project.comp != CompRegistry::default())
        {
            return Err(unsupported());
        }
        // A durable retirement only qualifies its own Closed session. Any
        // leftover passes, streams, segments or takes still require coverage.
        let mut coverage = Coverage::default();
        for (&id, session) in &recording.sessions {
            interrupted(cancelled)?;
            if session.id != id {
                return Err(invalid());
            }
            match session.state {
                SessionState::Closed if ledger.is_some_and(|l| l.contains_session(id)) => continue,
                SessionState::Finalized => {}
                _ => return Err(unsupported()),
            }
            let applied = recording.applied_commits.get(&id).ok_or_else(invalid)?;
            if let Some(native) = recording.native_recordings.get(&id) {
                coverage.add_native(native)?;
            } else {
                coverage.add_aligned(recording, id, applied)?;
            }
        }
        if recording.applied_commits.keys().any(|id| {
            recording
                .sessions
                .get(id)
                .is_none_or(|s| s.state != SessionState::Finalized)
        }) {
            return Err(invalid());
        }
        // Finalized may still contain a partial stream after selective adoption.
        if coverage.takes.len() != recording.takes.len()
            || coverage.segments.len() != recording.segments.len()
            || coverage.passes.len() != recording.passes.len()
            || coverage.streams.len() != recording.streams.len()
            || coverage.extents.len() != coverage.streams.len()
        {
            return Err(unsupported());
        }
        for punch in recording.punch_handle_recordings.values() {
            for stream in &punch.streams {
                let origin = &stream.origin;
                let retained = Extent::Retained {
                    frames: origin.source_frames,
                    sample_rate: punch.capture.sample_rate,
                    channels: origin.channel_map.len(),
                    raw_sha256: &origin.raw_sha256,
                };
                // Project validation already proved the Body segment
                // coverage and contiguous roles for this exact stream.
                if !matches!(coverage.extents.insert(stream.source_id, retained),
                    Some(Extent::Aligned { stream, .. }) if stream == origin.stream_id)
                {
                    return Err(invalid());
                }
            }
        }
        self.verify_sources(root, project, coverage.extents, cancelled)?;
        for (&id, applied) in &recording.applied_commits {
            let proof = CommitProof {
                applied: applied.clone(),
                media: applied
                    .source_ids
                    .iter()
                    .map(|source_id| {
                        let source = &project.sources[source_id];
                        (source.asset_id, source.content_digest.clone())
                    })
                    .collect(),
                punch_provenance: recording
                    .punch_handle_recordings
                    .get(&id)
                    .map(|punch| punch.provenance_sha256.clone()),
            };
            if self
                .commits
                .get(&id)
                .is_some_and(|previous| *previous != proof)
            {
                return Err(Failure::new("conflicting-recording-history"));
            }
            self.commits.insert(id, proof);
        }
        Ok(())
    }

    fn verify_sources(
        &mut self,
        root: &RootedDir,
        project: &Project,
        extents: BTreeMap<SourceId, Extent<'_>>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        for (id, extent) in extents {
            interrupted(cancelled)?;
            let source = project.sources.get(&id).ok_or_else(invalid)?;
            let asset = project.assets.get(&source.asset_id).ok_or_else(invalid)?;
            if source.state < SourceState::Committed || source.content_digest != asset.digest {
                return Err(invalid());
            }
            let digest = &source.content_digest;
            let hex = digest
                .strip_prefix("sha256:")
                .filter(|value| lower_hex(value, 64))
                .ok_or_else(unsupported)?;
            if !self.wavs.contains_key(digest) {
                let file = regular(root, &format!("media/blobs/sha256/{hex}"))?;
                let size = file.info().byte_len.ok_or_else(invalid)?;
                let wav =
                    inspect_finalized_recording_wav(file.into_file(), size, digest, cancelled)
                        .map_err(|error| {
                            if matches!(error, synvelis_player::ResolveError::Cancelled) {
                                Failure::new("cancelled")
                            } else {
                                invalid()
                            }
                        })?;
                self.wavs.insert(digest.clone(), wav);
            }
            let wav = &self.wavs[digest];
            extent.verify(wav)?;
            // Later clip edits may change authored placement/window or
            // delete initial clips; the immutable commit ID list is not
            // a promise those clips still exist. Validate live windows.
            for clip in project.clips.values().filter(|clip| clip.source_id == id) {
                let range = clip.playback.source_region;
                if range.start().value() < 0
                    || u64::try_from(range.end().value()).map_err(|_| invalid())? > wav.frames
                {
                    return Err(invalid());
                }
            }
        }
        Ok(())
    }
}

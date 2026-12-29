//! Non-RT, bounded validation of the same immutable freeze WAV bytes that will
//! be opened for playback. This proves output identity, not an original-track
//! lease or permission to activate a graph.

use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

use ruviform_audio_core::{AudioFormat, SampleFormat};
use ruviform_exec::CancellationToken;
use ruviform_media_io::{CodecFormat, CodecId, ContainerFormat, DecodeMode, Demuxer};
use ruviform_media_reader::SourceReader;
use sha2::{Digest, Sha256};
use synvelis_project::freeze_wav::{FREEZE_WAV_MAX_BYTES, FREEZE_WAV_MAX_FRAMES, FreezeWavFacts};
use synvelis_project::snapshot::ContentDigest;
use synvelis_project::track_freeze::{
    FREEZE_SOURCE_MAX_BYTES, FREEZE_SOURCE_TOTAL_MAX_BYTES, FrozenTrack,
};
use synvelis_project::{Project, SourceId, TrackId};

use crate::blob::{BlobSnapshotError, read_blob_snapshot};
use crate::error::ResolveError;

const CHUNK: usize = 4096;

/// Private bytes whose complete container and decoded PCM identity were
/// independently verified. No mutable path is reopened on playback.
pub struct VerifiedFreezeWavBytes {
    bytes: Arc<[u8]>,
    facts: FreezeWavFacts,
    canonical: AudioFormat,
}

impl VerifiedFreezeWavBytes {
    /// The facts established for the exact owned bytes.
    #[must_use]
    pub const fn facts(&self) -> FreezeWavFacts {
        self.facts
    }

    /// Canonical format measured by the same independent reader.
    #[must_use]
    pub const fn canonical(&self) -> AudioFormat {
        self.canonical
    }

    /// Open the same immutable bytes at frame zero, for the regular canonical
    /// source-reader/prefetch path.
    ///
    /// # Errors
    /// Returns a typed decoder error; never substitutes another source.
    pub fn into_reader(self) -> Result<SourceReader<'static>, ResolveError> {
        guarded(|| reader(self.bytes, self.facts))
    }
}

fn corrupt(detail: impl std::fmt::Display) -> ResolveError {
    ResolveError::Corrupt {
        detail: detail.to_string(),
    }
}

// The external demux/decoder may unwind. Contain that failure at the
// non-RT verification boundary, not in a renderer or callback.
fn guarded<T>(f: impl FnOnce() -> Result<T, ResolveError>) -> Result<T, ResolveError> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .map_err(|_| corrupt("freeze WAV decoder panicked"))?
}

fn checkpoint(cancel: &CancellationToken) -> Result<(), ResolveError> {
    if cancel.is_cancelled() {
        Err(ResolveError::Cancelled)
    } else {
        Ok(())
    }
}

fn reader(bytes: Arc<[u8]>, facts: FreezeWavFacts) -> Result<SourceReader<'static>, ResolveError> {
    let demuxer = ruviform_io_symphonia::open_demuxer(Cursor::new(bytes)).map_err(corrupt)?;
    let [stream] = demuxer.streams() else {
        return Err(corrupt("expected one freeze WAV stream"));
    };
    let Some(CodecFormat::Audio(native)) = stream.codec.native_format.get() else {
        return Err(corrupt("missing freeze WAV native format"));
    };
    if demuxer.container().format != ContainerFormat::Wav
        || stream.codec.codec != CodecId::Pcm
        || native.sample_format != SampleFormat::F32
        || native.sample_rate.get() != facts.sample_rate
        || native.layout.channels() != u32::from(facts.channels)
    {
        return Err(corrupt("unexpected freeze WAV wire format"));
    }
    let stream_id = stream.stream.id;
    let reader =
        SourceReader::open(Box::new(demuxer), stream_id, DecodeMode::Canonical).map_err(corrupt)?;
    let canonical = reader.metadata().canonical;
    if canonical.sample_rate.get() != facts.sample_rate
        || canonical.layout.channels() != u32::from(facts.channels)
    {
        return Err(corrupt("freeze WAV canonical geometry mismatch"));
    }
    Ok(reader)
}

/// Validate the complete bounded WAV and decoded PCM before admitting it to
/// media preparation. The optional producer planes are compared sample for
/// sample by bit pattern in addition to the independently measured digest.
/// Neither the producer planes nor the original media are needed to re-open
/// an already verified artifact: the persisted output identity is sufficient.
///
/// # Errors
/// Cancellation, bounds violations, byte length/hash, container/wire format,
/// decoded geometry, non-finite PCM, exact sample comparison or PCM hash
/// failure are returned before any verified reader is granted.
pub fn verify_freeze_wav(
    bytes: Vec<u8>,
    facts: FreezeWavFacts,
    producer_planes: Option<&[Vec<f32>]>,
    cancel: &CancellationToken,
) -> Result<VerifiedFreezeWavBytes, ResolveError> {
    checkpoint(cancel)?;
    if facts.frames == 0
        || facts.frames > FREEZE_WAV_MAX_FRAMES
        || facts.byte_len > FREEZE_WAV_MAX_BYTES
        || facts.sample_rate == 0
        || !matches!(facts.channels, 1 | 2)
    {
        return Err(corrupt("freeze WAV receipt exceeds supported geometry"));
    }
    let byte_len = u64::try_from(bytes.len()).map_err(corrupt)?;
    if byte_len != facts.byte_len {
        return Err(corrupt("freeze WAV byte length mismatch"));
    }
    let wav_sha256: [u8; 32] = Sha256::digest(&bytes).into();
    if wav_sha256 != facts.wav_sha256 {
        return Err(corrupt("freeze WAV digest mismatch"));
    }
    let channels = usize::from(facts.channels);
    let frames = usize::try_from(facts.frames).map_err(corrupt)?;
    if producer_planes.is_some_and(|planes| {
        planes.len() != channels || planes.iter().any(|plane| plane.len() != frames)
    }) {
        return Err(corrupt("freeze producer PCM geometry mismatch"));
    }

    let bytes: Arc<[u8]> = bytes.into();
    let canonical = guarded(|| {
        let mut reader = reader(Arc::clone(&bytes), facts)?;
        let canonical = reader.metadata().canonical;
        let mut pcm = Sha256::new();
        pcm.update(b"synvelis/track-freeze/pcm/v1\0");
        pcm.update(facts.sample_rate.to_le_bytes());
        pcm.update(u32::from(facts.channels).to_le_bytes());
        pcm.update(facts.frames.to_le_bytes());
        let mut scratch = vec![vec![0.0f32; CHUNK]; channels];
        let mut decoded = 0usize;
        loop {
            checkpoint(cancel)?;
            let mut views: Vec<&mut [f32]> = scratch.iter_mut().map(Vec::as_mut_slice).collect();
            let outcome = reader.read_planar(&mut views, CHUNK).map_err(corrupt)?;
            let end = decoded
                .checked_add(outcome.frames)
                .filter(|end| *end <= frames)
                .ok_or_else(|| corrupt("freeze WAV decoded frame count mismatch"))?;
            for frame in decoded..end {
                for (channel, plane) in scratch.iter().enumerate() {
                    let sample = plane[frame - decoded];
                    if !sample.is_finite()
                        || producer_planes.is_some_and(|expected| {
                            sample.to_bits() != expected[channel][frame].to_bits()
                        })
                    {
                        return Err(corrupt("freeze WAV decoded sample mismatch"));
                    }
                    pcm.update(sample.to_bits().to_le_bytes());
                }
            }
            decoded = end;
            if outcome.eof {
                break;
            }
            if outcome.frames == 0 {
                return Err(corrupt("freeze WAV decoder made no progress"));
            }
        }
        let digest: [u8; 32] = pcm.finalize().into();
        if decoded != frames || digest != facts.pcm_sha256 {
            return Err(corrupt("freeze WAV PCM length or digest mismatch"));
        }
        checkpoint(cancel)?;
        Ok(canonical)
    })?;
    Ok(VerifiedFreezeWavBytes {
        bytes,
        facts,
        canonical,
    })
}

fn checked_snapshot_error(error: BlobSnapshotError) -> ResolveError {
    match error {
        BlobSnapshotError::Budget => corrupt("freeze media byte budget exceeded"),
        BlobSnapshotError::Resolve(error) => error,
    }
}

/// Recheck the selected binding and return the IDs of absent originals.
/// An I/O, content or metadata mismatch is not a missing
/// original. This method deliberately permits absence for Frozen playback;
/// an explicit Unfreeze must require the returned list to be empty.
///
/// # Errors
/// Invalid binding, changed or unverified bytes, cancellation, read/size
/// errors. Missing originals are reported as IDs, not faked PCM.
pub fn verify_frozen_originals(
    project: &Project,
    binding: &FrozenTrack,
    media_root: &Path,
    cancel: &CancellationToken,
) -> Result<Vec<SourceId>, ResolveError> {
    checkpoint(cancel)?;
    binding.validate_selected_for(project).map_err(corrupt)?;
    let mut missing = Vec::new();
    let mut remaining = FREEZE_SOURCE_TOTAL_MAX_BYTES;
    for (&id, pin) in &binding.inputs {
        let source = project
            .sources
            .get(&id)
            .ok_or(ResolveError::UnresolvedSource { source_id: id })?;
        match read_blob_snapshot(
            media_root,
            &source.content_digest,
            remaining.min(FREEZE_SOURCE_MAX_BYTES),
            &|| cancel.is_cancelled(),
        ) {
            Ok((bytes, strong)) => {
                if strong != pin.digest {
                    return Err(ResolveError::HashMismatch {
                        expected: pin.digest.to_string(),
                        actual: strong.to_string(),
                    });
                }
                remaining = remaining
                    .checked_sub(bytes.len())
                    .ok_or_else(|| corrupt("freeze original byte budget exceeded"))?;
            }
            Err(BlobSnapshotError::Resolve(ResolveError::MissingMedia { .. })) => {
                missing.push(id);
            }
            Err(error) => return Err(checked_snapshot_error(error)),
        }
    }
    checkpoint(cancel)?;
    Ok(missing)
}

/// Non-RT evidence for one frozen track's verified source. Missing original
/// media is a diagnostic, not a successful verification of those originals.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrozenPlaybackEvidence {
    /// Track whose original clip playback is replaced.
    pub track: TrackId,
    /// Independently verified derived source actually opened.
    pub source_id: SourceId,
    /// Original source IDs absent at preparation time.
    pub missing_originals: Vec<SourceId>,
}

/// Verified frozen output and honest original availability evidence. The
/// original reader is never used as a fallback output.
pub struct FrozenPlaybackReady {
    wav: VerifiedFreezeWavBytes,
    evidence: FrozenPlaybackEvidence,
    digest: ContentDigest,
}

impl FrozenPlaybackReady {
    /// Exact geometry and encoded/decoded output facts.
    #[must_use]
    pub const fn facts(&self) -> FreezeWavFacts {
        self.wav.facts()
    }

    /// Canonical format measured from the verified bytes.
    #[must_use]
    pub const fn canonical(&self) -> AudioFormat {
        self.wav.canonical()
    }

    /// Pinned original inputs that are absent. Playback remains verified;
    /// explicit original editing/restoration must refuse these dependencies.
    #[must_use]
    pub fn missing_originals(&self) -> &[SourceId] {
        &self.evidence.missing_originals
    }

    /// Evidence captured when opening these exact bytes.
    #[must_use]
    pub const fn evidence(&self) -> &FrozenPlaybackEvidence {
        &self.evidence
    }

    /// Strong address of the exact verified artifact bytes.
    #[must_use]
    pub const fn digest(&self) -> ContentDigest {
        self.digest
    }

    /// Open the same independently verified immutable WAV bytes.
    ///
    /// # Errors
    /// Typed decoder error, no substitute reader.
    pub fn into_reader(self) -> Result<SourceReader<'static>, ResolveError> {
        self.wav.into_reader()
    }
}

/// Non-RT preparation of a frozen binding from its canonical project media
/// root. The binding must still be selected by this project snapshot.
/// Missing originals alone are tolerated; any changed original identity,
/// invalid cut or missing/corrupt output is unavailable.
///
/// # Errors
/// Returns the underlying metadata, resolver, verification or decoder
/// failure before a frozen playback reader is granted.
pub fn prepare_frozen_playback(
    project: &Project,
    binding: &FrozenTrack,
    media_root: &Path,
    cancel: &CancellationToken,
) -> Result<FrozenPlaybackReady, ResolveError> {
    let missing_originals = verify_frozen_originals(project, binding, media_root, cancel)?;
    let source =
        project
            .sources
            .get(&binding.artifact_source)
            .ok_or(ResolveError::UnresolvedSource {
                source_id: binding.artifact_source,
            })?;
    let cap = usize::try_from(binding.output.byte_len).map_err(corrupt)?;
    let (bytes, strong) = read_blob_snapshot(media_root, &source.content_digest, cap, &|| {
        cancel.is_cancelled()
    })
    .map_err(checked_snapshot_error)?;
    if strong != binding.artifact_digest {
        return Err(ResolveError::HashMismatch {
            expected: binding.artifact_digest.to_string(),
            actual: strong.to_string(),
        });
    }
    let wav = verify_freeze_wav(bytes, binding.output, None, cancel)?;
    Ok(FrozenPlaybackReady {
        wav,
        evidence: FrozenPlaybackEvidence {
            track: binding.cut.track,
            source_id: binding.artifact_source,
            missing_originals,
        },
        digest: strong,
    })
}

/// Verify a prospective history transition without changing either project.
/// Removing or replacing a frozen binding requires all its originals; adding
/// one requires the complete derived WAV and any originals that do exist.
/// Unchanged bindings (e.g. Undo of a fader edit) need no transition admission.
///
/// # Errors
/// Absent originals on a restoration, or any invalid/mismatched source.
pub fn verify_frozen_history_transition(
    current: &Project,
    candidate: &Project,
    media_root: &Path,
    cancel: &CancellationToken,
) -> Result<(), ResolveError> {
    for (track, binding) in &current.frozen_tracks {
        if candidate.frozen_tracks.get(track) != Some(binding) {
            let missing = verify_frozen_originals(current, binding, media_root, cancel)?;
            if !missing.is_empty() {
                return Err(corrupt(format!(
                    "frozen track {track} cannot restore absent originals {missing:?}"
                )));
            }
        }
    }
    for (track, binding) in &candidate.frozen_tracks {
        if current.frozen_tracks.get(track) != Some(binding) {
            prepare_frozen_playback(candidate, binding, media_root, cancel)?;
        }
    }
    Ok(())
}

//! Same-ID Saved Freeze V1 backing media, using existing product facts.
use std::collections::BTreeMap;

use ruviform_exec::CancellationToken;
use synvelis_player::freeze_wav::verify_freeze_wav;
use synvelis_project::{
    ContentDigest, Project,
    freeze_wav::{FREEZE_WAV_MAX_BYTES, FreezeWavFacts},
    track_freeze::{FREEZE_SOURCE_MAX_BYTES, FREEZE_SOURCE_TOTAL_MAX_BYTES},
};

use super::{Failure, Result, RootedDir, interrupted, read_small};

#[cfg(test)]
#[path = "freeze_profile_tests.rs"]
mod tests;

/// Historic saves may refer to the same immutable source and output.
/// Each exact WAV receipt is decoded using the existing playback verifier;
/// each original byte count still contributes to its binding's input cap.
#[derive(Default)]
pub(super) struct FreezeProof {
    originals: BTreeMap<ContentDigest, usize>,
    waves: BTreeMap<ContentDigest, FreezeWavFacts>,
}

fn media_name(digest: ContentDigest) -> Result<String> {
    let text = digest.to_string();
    let hex = text
        .strip_prefix("sha256:")
        .ok_or(Failure::new("unsupported-content-identity"))?;
    Ok(format!("media/blobs/sha256/{hex}"))
}

impl FreezeProof {
    pub(super) fn verify(
        &mut self,
        root: &RootedDir,
        project: &Project,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        for binding in project.frozen_tracks.values() {
            interrupted(cancelled)?;
            binding
                .validate_selected_for(project)
                .map_err(|_| Failure::new("invalid-frozen-binding"))?;
            let mut remaining = FREEZE_SOURCE_TOTAL_MAX_BYTES;
            for (id, pin) in &binding.inputs {
                let source = project
                    .sources
                    .get(id)
                    .ok_or(Failure::new("invalid-frozen-binding"))?;
                // Ordinary backup admits SHA-256 CAS only. The same
                // existing immutable original must be included even
                // when Frozen playback could proceed without it.
                if source.content_digest.to_ascii_lowercase() != pin.digest.to_string() {
                    return Err(Failure::new("unsupported-content-identity"));
                }
                let length = self.original(root, pin.digest, cancelled)?;
                remaining = remaining
                    .checked_sub(length)
                    .ok_or(Failure::new("freeze-original-budget"))?;
            }
            let digest = binding.artifact_digest;
            if self.waves.get(&digest) != Some(&binding.output) {
                let bytes = read_small(
                    root,
                    &media_name(digest)?,
                    binding.output.byte_len.min(FREEZE_WAV_MAX_BYTES),
                    cancelled,
                )?;
                // Reuse the bounded real PCM decoder and the persisted
                // product output facts; no new Freeze producer/contract.
                let result =
                    verify_freeze_wav(bytes, binding.output, None, &CancellationToken::new());
                interrupted(cancelled)?;
                result.map_err(|_| Failure::new("invalid-frozen-output"))?;
                self.waves.insert(digest, binding.output);
            }
        }
        Ok(())
    }

    fn original(
        &mut self,
        root: &RootedDir,
        digest: ContentDigest,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<usize> {
        interrupted(cancelled)?;
        if let Some(&length) = self.originals.get(&digest) {
            return Ok(length);
        }
        let bytes = read_small(
            root,
            &media_name(digest)?,
            FREEZE_SOURCE_MAX_BYTES as u64,
            cancelled,
        )?;
        if ContentDigest::sha256(&bytes) != digest {
            return Err(Failure::new("invalid-frozen-original"));
        }
        let length = bytes.len();
        self.originals.insert(digest, length);
        Ok(length)
    }
}

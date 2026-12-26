//! Narrow same-ID Saved picture verification; no display or playback
//! ownership. Verified media belongs to the existing local CAS.
use std::collections::BTreeSet;

use synvelis_player::{
    matroska_picture::verify_saved_cfr_matroska_reference,
    picture::{MAX_INDEXED_AVI_BYTES, verify_saved_cfr_avi_reference},
};
use synvelis_project::{ContentDigest, Project, picture::PictureItem};

use super::{Failure, Result, RootedDir, interrupted, read_small};

const MAX_STEPS: usize = 65_536;
type Original = (ContentDigest, u32, u32, u32, i64);

/// A backup can have repeated cuts and many historic snapshots. Validate
/// each distinct selected original evidence once; a different clock or
/// source end is a different witness, not an alias of the same digest.
#[derive(Default)]
pub(super) struct PictureProof {
    originals: BTreeSet<Original>,
    has_matroska: bool,
}

impl PictureProof {
    /// The combined Saved profile requires at least one real classic AVI
    /// original and may not include a native Matroska in any saved edition.
    pub(super) fn classic_avi_only(&self) -> bool {
        !self.originals.is_empty() && !self.has_matroska
    }

    pub(super) fn verify(
        &mut self,
        root: &RootedDir,
        project: &Project,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        let Some(picture) = &project.picture else {
            return Ok(());
        };
        for item in &picture.items {
            interrupted(cancelled)?;
            let PictureItem::Clip(reference) = item else {
                continue;
            };
            if reference.vfr.is_some() {
                return Err(Failure::new("unqualified-picture-original"));
            }
            let id = (
                reference.asset_digest,
                reference.stream_id,
                reference.source_time_base.num,
                reference.source_time_base.den,
                reference.source_end,
            );
            if self.originals.contains(&id) {
                continue;
            }
            let digest = reference.asset_digest.to_string();
            let hex = digest
                .strip_prefix("sha256:")
                .ok_or(Failure::new("unqualified-picture-original"))?;
            let bytes = read_small(
                root,
                &format!("media/blobs/sha256/{hex}"),
                MAX_INDEXED_AVI_BYTES as u64,
                cancelled,
            )?;
            let matroska = bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]);
            let verified = if matroska {
                verify_saved_cfr_matroska_reference(reference, bytes, MAX_STEPS, cancelled).is_ok()
            } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"AVI ") {
                verify_saved_cfr_avi_reference(reference, bytes, MAX_STEPS, cancelled).is_ok()
            } else {
                false
            };
            interrupted(cancelled)?;
            if !verified {
                return Err(Failure::new("unqualified-picture-original"));
            }
            self.has_matroska |= matroska;
            self.originals.insert(id);
        }
        Ok(())
    }
}

//! Narrow bounded Saved picture verification and exclusive picture fork
//! proof; no display or playback ownership. Verified media belongs
//! to the existing local CAS.
use std::collections::BTreeSet;

use synvelis_player::{
    matroska_picture::verify_saved_cfr_matroska_reference,
    picture::{MAX_INDEXED_AVI_BYTES, verify_saved_cfr_avi_reference},
};
use synvelis_project::{ContentDigest, Project, picture::PictureItem};

use super::{Failure, Result, RootedDir, interrupted, read_small};

const MAX_STEPS: usize = 65_536;
type Original = (ContentDigest, u32, u32, u32, i64, i64, i64);

/// Private post-verification container classification. Never infer this
/// kind from an authored picture row or a file suffix.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ForkPictureKind {
    ClassicAvi,
    NativeMatroska,
}

/// A backup can have repeated cuts and many historic snapshots. Validate
/// each distinct selected original evidence once. In particular, a
/// native selected stream can start at a nonzero PTS: a previously
/// verified later cut must not qualify an earlier, unavailable interval.
#[derive(Default)]
pub(super) struct PictureProof {
    originals: BTreeSet<Original>,
    has_matroska: bool,
    has_avi: bool,
}

impl PictureProof {
    /// Each named combined Saved profile needs at least one actual
    /// verified original of its exclusive container kind.
    pub(super) fn classic_avi_only(&self) -> bool {
        self.has_avi && !self.has_matroska
    }

    pub(super) fn native_matroska_only(&self) -> bool {
        self.has_matroska && !self.has_avi
    }

    pub(super) fn fork_kind(&self) -> Option<ForkPictureKind> {
        if self.classic_avi_only() {
            Some(ForkPictureKind::ClassicAvi)
        } else if self.native_matroska_only() {
            Some(ForkPictureKind::NativeMatroska)
        } else {
            None
        }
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
                reference.source_in,
                reference.duration,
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
            // Classify only after the actual selected original verifier,
            // never from Project metadata or the header alone.
            self.has_matroska |= matroska;
            self.has_avi |= !matroska;
            self.originals.insert(id);
        }
        Ok(())
    }
}

//! Durable same-parent publication for an explicitly approved bounce.
use std::{
    ffi::OsStr,
    io::{self, Write},
    num::NonZeroU64,
};

use ruviform_io_file::{
    Durability, DurabilityEvidence, FileError, FileErrorKind, PublishEffect, PublishFailure,
    PublishMode, PublishOptions, PublishParent, ReadLeafParent, rooted::RelativePath,
};
use synvelis_project::ContentDigest;
use synvelis_render::ExportJob;

use super::{BounceApplied, ExistingBounce, ExistingBounceError, digest_leaf, verify_reader};
use crate::SynvelisApp;

/// A verified live edit, plus the sync evidence of this ticket's new blob, if any.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BounceDelivery {
    /// Asset, source, clip and the resulting live revision.
    pub applied: BounceApplied,
    /// None for a previously existing verified blob; it is not a durability
    /// claim about a file this call did not create.
    pub publication: Option<DurabilityEvidence>,
}

/// Publication/adoption failure; a failed publish is never treated as success.
#[derive(Debug)]
#[non_exhaustive]
pub enum PublishBounceError {
    /// Existing protection refused the project edit, or input/output hash changed.
    Adoption(ExistingBounceError),
    /// The held-parent cap or single-leaf read failed (including Unsupported).
    File(FileError),
    /// Anonymous staging write failed before publication.
    StageWrite(io::Error),
    /// The native attempt failed. The underlying failure retains the publication
    /// effect and durability; the App neither adopts nor retries in this call.
    Publish(Box<PublishFailure>),
    /// The strict publish unexpectedly supplied no file-and-directory sync proof.
    MissingDurability,
    /// An earlier attempt with this ticket left an uncertain durability or publication effect.
    PriorPublishUncertain,
}

impl From<ExistingBounceError> for PublishBounceError {
    fn from(error: ExistingBounceError) -> Self {
        Self::Adoption(error)
    }
}

impl From<FileError> for PublishBounceError {
    fn from(error: FileError) -> Self {
        Self::File(error)
    }
}

impl SynvelisApp {
    /// Publish the exact prepared WAV in the active bundle's SHA-256 directory,
    /// then apply the same verified copy operation as existing-blob adoption.
    ///
    /// A missing leaf is created atomically without replacement and both file
    /// and directory are synced. Read back the final leaf through that same
    /// held parent and require the independently render-verified WAV hash.
    /// Reuse an existing valid leaf without overwriting or claiming durability.
    /// A successfully published but unadopted blob remains unreferenced.
    ///
    /// # Errors
    /// Stale/cancelled tickets, changed input, altered destination, unsupported
    /// storage, failed publication or changed final bytes leave Project and
    /// Saved HEAD untouched. A failed publish can have an indeterminate or
    /// published filesystem effect and invalidates this ticket for adoption;
    /// inspect it rather than assuming durability on a retry. No fallback writes.
    pub fn publish_and_adopt_bounce(
        &mut self,
        ticket: &mut ExistingBounce,
        job: &ExportJob,
    ) -> Result<BounceDelivery, PublishBounceError> {
        self.publish_bounce_with(ticket, job, publish_new)
    }

    fn publish_bounce_with(
        &mut self,
        ticket: &mut ExistingBounce,
        job: &ExportJob,
        publish: impl FnOnce(
            &PublishParent,
            &OsStr,
            &[u8],
            &ExportJob,
        ) -> Result<DurabilityEvidence, PublishBounceError>,
    ) -> Result<BounceDelivery, PublishBounceError> {
        if ticket.publish_uncertain {
            return Err(PublishBounceError::PriorPublishUncertain);
        }
        if self.verify_bounce_ticket(ticket, job)?.is_some() {
            let applied = self.adopt_existing_bounce(ticket, job)?;
            return Ok(ticket.delivery.unwrap_or(BounceDelivery {
                applied,
                publication: None,
            }));
        }

        let (selected, _) = self.bounce_store()?;
        let child = RelativePath::new("media/blobs/sha256")?;
        let (publisher, reader) =
            PublishParent::open_selected_child_with_leaf_read(selected, &ticket.root, &child)?;
        reader.verify_expected_directory(&ticket.dir)?;

        let audio = ticket.prepared.audio();
        let digest = audio.evidence().wav_sha256;
        let leaf_name = digest.to_string();
        let leaf = OsStr::new(digest_leaf(&leaf_name)?);
        let bytes = audio.wav_bytes();
        let len = bytes.len();
        let publication = match readback(&reader, leaf, digest, len, job) {
            Err(PublishBounceError::File(e)) if e.kind() == FileErrorKind::NotFound => {
                let result = publish(&publisher, leaf, bytes, job);
                Some(record_attempt(result, &mut ticket.publish_uncertain)?)
            }
            other => {
                other?;
                None
            }
        };
        let replay = self.verify_bounce_ticket(ticket, job)?;
        readback(&reader, leaf, digest, len, job)?;
        let applied = self.commit_verified_bounce(ticket, replay, job)?;
        let delivery = BounceDelivery {
            applied,
            publication,
        };
        ticket.delivery = Some(delivery);
        Ok(delivery)
    }
}

fn readback(
    reader: &ReadLeafParent,
    leaf: &OsStr,
    digest: ContentDigest,
    len: usize,
    job: &ExportJob,
) -> Result<(), PublishBounceError> {
    let (mut stream, file_len) = reader.open_regular_leaf(leaf)?;
    if Some(file_len) != u64::try_from(len).ok() {
        return Err(ExistingBounceError::ChangedBlob.into());
    }
    verify_reader(&mut stream, digest, Some(len), job)?;
    Ok(())
}

fn publish_new(
    parent: &PublishParent,
    leaf: &OsStr,
    bytes: &[u8],
    job: &ExportJob,
) -> Result<DurabilityEvidence, PublishBounceError> {
    if job.cancel.is_cancelled() {
        return Err(ExistingBounceError::Cancelled.into());
    }
    let limit = u64::try_from(bytes.len())
        .ok()
        .and_then(NonZeroU64::new)
        .ok_or(ExistingBounceError::ChangedBlob)?;
    let mut stage = parent.stage_create_new(leaf, limit)?;
    for chunk in bytes.chunks(8192) {
        if job.cancel.is_cancelled() {
            return Err(ExistingBounceError::Cancelled.into());
        }
        stage
            .write_all(chunk)
            .map_err(PublishBounceError::StageWrite)?;
    }
    if job.cancel.is_cancelled() {
        return Err(ExistingBounceError::Cancelled.into());
    }
    let receipt = stage
        .seal()
        .publish(PublishOptions::new(
            PublishMode::CreateNew,
            Durability::FileAndDirectorySync,
        ))
        .map_err(|failure| PublishBounceError::Publish(Box::new(failure)))?;
    let evidence = receipt.durability();
    if evidence != DurabilityEvidence::FileAndDirectorySynced {
        return Err(PublishBounceError::MissingDurability);
    }
    Ok(evidence)
}

fn record_attempt(
    result: Result<DurabilityEvidence, PublishBounceError>,
    uncertain: &mut bool,
) -> Result<DurabilityEvidence, PublishBounceError> {
    let requires_recovery = match &result {
        Err(PublishBounceError::Publish(error)) => error.effect() != PublishEffect::NotPublished,
        Err(PublishBounceError::MissingDurability) => true,
        _ => false,
    };
    *uncertain |= requires_recovery;
    result
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::fs;

    use super::*;

    mod bounce_fixture {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/support/bounce_fixture.rs"
        ));
    }

    #[test]
    fn indeterminate_native_publish_cannot_adopt_the_same_ticket_by_replay() {
        use bounce_fixture::{fixture, leaf, prep};

        let mut f = fixture();
        let mut ticket = prep(&f);
        let before = f.app.workspace().session().project().clone();
        let revision = f.app.workspace().session().revision();
        let saved_head = fs::read(f.root.0.join("HEAD")).unwrap();
        let input = fs::read(&f.input).unwrap();
        let output = leaf(
            &f.root.0,
            &ticket.preview().audio().evidence().wav_sha256.to_string(),
        );
        assert!(!output.exists());
        let job = ExportJob::new();
        let result = f
            .app
            .publish_bounce_with(&mut ticket, &job, |parent, leaf, bytes, job| {
                // Deterministic competing writer after our missing-leaf check.
                // It leaves correct bytes without proving our file+directory sync.
                fs::write(&output, bytes).unwrap();
                publish_new(parent, leaf, bytes, job)
            });
        assert!(matches!(
            result,
            Err(PublishBounceError::Publish(e)) if e.effect() == PublishEffect::Indeterminate
        ));
        assert_eq!(
            fs::read(&output).unwrap(),
            ticket.preview().audio().wav_bytes()
        );
        assert!(matches!(
            f.app.publish_and_adopt_bounce(&mut ticket, &job),
            Err(PublishBounceError::PriorPublishUncertain)
        ));
        assert!(matches!(
            f.app.adopt_existing_bounce(&mut ticket, &job),
            Err(ExistingBounceError::Unavailable)
        ));
        assert_eq!(f.app.workspace().session().revision(), revision);
        assert_eq!(f.app.workspace().session().project(), &before);
        assert_eq!(fs::read(f.root.0.join("HEAD")).unwrap(), saved_head);
        assert_eq!(fs::read(&f.input).unwrap(), input);

        // A newly prepared, independent adoption can verify that existing leaf,
        // but receives no durability credit for the failed prior publication.
        let mut fresh = prep(&f);
        let delivery = f.app.publish_and_adopt_bounce(&mut fresh, &job).unwrap();
        assert_eq!(delivery.publication, None);
        let session = f.app.workspace_mut().session_mut();
        assert!(session.undo().unwrap());
        assert_eq!(session.project(), &before);
    }
}

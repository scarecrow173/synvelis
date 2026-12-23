//! Explicit verification and adoption of a bus bounce in the selected local bundle.
//! No fallback store, implicit save, GUI or realtime callback.

use std::{cell::Cell, collections::BTreeSet, io::Read, path::Path};

use ruviform_io_file::{
    FileErrorKind,
    rooted::{FollowMode, RelativePath, RootedDir},
};
use sha2::{Digest as _, Sha256};
use synvelis_project::{
    AssetId, ClipId, ClipPlayback, ContentDigest, PlaybackMapping, ProjectRevision, SourceFrame,
    SourceId, SourceRange,
};
use synvelis_render::{
    ExportJob,
    export::bounce::{
        BounceCopyError, BounceDestination, BounceRequest, PreparedBounceCopy,
        onepole::{save_onepole_presets, verify_onepole_selection},
        prepare_bus_bounce_copy, prepare_bus_bounce_copy_with_onepole,
    },
};

use crate::{
    SynvelisApp,
    app::{LibraryImportBinding, project_mutation_gate},
};

mod publish;
mod register;

pub use publish::{BounceDelivery, PublishBounceError};

/// A ticket tied to the App's selected controller and held, existing SHA-256 directory.
/// Cannot be deserialized, forged from a digest, or applied to an injected store.
pub struct ExistingBounce {
    prepared: PreparedBounceCopy,
    root: RootedDir,
    dir: RootedDir,
    frames: i64,
    applied: Option<BounceApplied>,
    state_basis: Option<(ProjectRevision, String)>,
    delivery: Option<BounceDelivery>,
    publish_uncertain: bool,
}

impl ExistingBounce {
    /// Read the verified PCM evidence and explicit placement before approving the copy.
    #[must_use]
    pub const fn preview(&self) -> &PreparedBounceCopy {
        &self.prepared
    }
}

/// Single live edit, not a save receipt or evidence of new blob publication.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BounceApplied {
    /// Asset for the already existing verified WAV.
    pub asset: AssetId,
    /// Verified project source, pointing to the asset.
    pub source: SourceId,
    /// New copy; original clips are not replaced.
    pub clip: ClipId,
    /// Live revision produced by this one edit.
    pub revision: ProjectRevision,
}

/// Failures of the selected-bundle, existing-only adoption path.
#[derive(Debug)]
pub enum ExistingBounceError {
    /// No active local directory-bundle binding.
    NoLocalBundle,
    /// Preparation failed before a project edit was possible.
    Prepare(BounceCopyError),
    /// Ticket is stale, belongs to another session, or selected directory changed.
    Stale,
    /// Transport or recording state disallows an authoring edit.
    MutationUnavailable,
    /// Explicit cancellation before committing.
    Cancelled,
    /// Output has not been published to this selected store. Nothing was created.
    NotPublished,
    /// An input or the sealed output failed byte verification.
    ChangedBlob,
    /// Could not obtain/inspect an existing regular file or bound directory.
    Unavailable,
    /// Project CAS/validation failed. No new source/clip or undo entry.
    Project(synvelis_project::Error),
}

fn selected_dir(bundle: &RootedDir) -> Result<RootedDir, ExistingBounceError> {
    let rel =
        RelativePath::new("media/blobs/sha256").map_err(|_| ExistingBounceError::Unavailable)?;
    bundle
        .open_dir(&rel, FollowMode::NoFollow)
        .map_err(|_| ExistingBounceError::Unavailable)
}

fn verify(
    dir: &RootedDir,
    digest: ContentDigest,
    output_len: Option<usize>,
    job: &ExportJob,
) -> Result<(), ExistingBounceError> {
    let named = digest.to_string();
    let leaf =
        RelativePath::new(digest_leaf(&named)?).map_err(|_| ExistingBounceError::ChangedBlob)?;
    let mut file = dir.open_regular(&leaf, FollowMode::NoFollow).map_err(|e| {
        if e.kind() == FileErrorKind::NotFound {
            if output_len.is_some() {
                ExistingBounceError::NotPublished
            } else {
                ExistingBounceError::ChangedBlob
            }
        } else {
            ExistingBounceError::Unavailable
        }
    })?;
    if let Some(len) = output_len
        && file.info().byte_len != u64::try_from(len).ok()
    {
        return Err(ExistingBounceError::ChangedBlob);
    }
    verify_reader(&mut file, digest, output_len, job)
}

fn digest_leaf(named: &str) -> Result<&str, ExistingBounceError> {
    named
        .strip_prefix("sha256:")
        .ok_or(ExistingBounceError::ChangedBlob)
}

fn verify_reader(
    file: &mut impl Read,
    digest: ContentDigest,
    output_len: Option<usize>,
    job: &ExportJob,
) -> Result<(), ExistingBounceError> {
    let mut h = Sha256::new();
    let mut buf = [0_u8; 8192];
    let mut seen = 0_u64;
    loop {
        if job.cancel.is_cancelled() {
            return Err(ExistingBounceError::Cancelled);
        }
        let n = file
            .read(&mut buf)
            .map_err(|_| ExistingBounceError::Unavailable)?;
        if n == 0 {
            break;
        }
        seen = seen
            .checked_add(u64::try_from(n).map_err(|_| ExistingBounceError::ChangedBlob)?)
            .ok_or(ExistingBounceError::ChangedBlob)?;
        if output_len.is_some_and(|len| u64::try_from(len).is_ok_and(|limit| seen > limit)) {
            return Err(ExistingBounceError::ChangedBlob);
        }
        h.update(&buf[..n]);
    }
    let actual: [u8; 32] = h.finalize().into();
    if output_len.is_some_and(|len| u64::try_from(len).ok() != Some(seen))
        || &actual != digest.as_bytes()
    {
        return Err(ExistingBounceError::ChangedBlob);
    }
    Ok(())
}

impl SynvelisApp {
    fn bounce_store(&self) -> Result<(&Path, &Path), ExistingBounceError> {
        let LibraryImportBinding::LocalBundle(Some(ports)) = &self.library_import else {
            return Err(ExistingBounceError::NoLocalBundle);
        };
        let root = self
            .bundle_path
            .as_deref()
            .map(Path::new)
            .ok_or(ExistingBounceError::NoLocalBundle)?;
        Ok((root, ports.store.media_root()))
    }

    /// Explicitly persist frame-zero settings for every registered first-party
    /// `OnePole` of the current saved project. Does not save the project, adopt a
    /// bounce, overwrite a project edit or capture the running engine.
    ///
    /// # Errors
    /// Refuses an unsaved project, an active transport/recording, partial or
    /// foreign registrations, incompatible geometry, or a failed strict save.
    pub fn save_bounce_onepole_presets(
        &self,
        rate: u32,
        presets: &std::collections::BTreeMap<
            synvelis_project::ProcessorId,
            synvelis_render::processor::onepole_preset::OnePoleFrameZero,
        >,
    ) -> Result<synvelis_project::PluginStateReceipt, String> {
        let session = self.workspace.session();
        project_mutation_gate(session, "saving first-party bounce presets")
            .map_err(|e| e.message)?;
        self.bounce_store().map_err(|_| "no local bounce bundle")?;
        let store = self
            .store
            .as_ref()
            .ok_or("no selected project store")?
            .plugin_state_store()
            .map_err(|e| e.to_string())?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_secs()
            .to_string();
        save_onepole_presets(session.controller(), store, rate, presets, now)
    }

    /// Render a non-mutating preview from the App's actual local bundle. This ticket is usable
    /// for adoption only if its exact WAV already exists under its canonical digest.
    ///
    /// # Errors
    /// No selected local bundle, stale project, unsupported source/lane or render/IO failure.
    pub fn prepare_existing_bounce(
        &self,
        source: BounceRequest,
        target: BounceDestination,
        job: &ExportJob,
    ) -> Result<ExistingBounce, ExistingBounceError> {
        let (root, media) = self.bounce_store()?;
        let root = RootedDir::open(root).map_err(|_| ExistingBounceError::Unavailable)?;
        let dir = selected_dir(&root)?;
        let frames = source
            .range
            .end
            .checked_sub(source.range.start)
            .and_then(|f| i64::try_from(f).ok())
            .ok_or(ExistingBounceError::Prepare(BounceCopyError::InvalidRange))?;
        let controller = self.workspace.session().controller();
        let (prepared, state_basis) = if controller.live().routing.processors.is_empty() {
            (
                prepare_bus_bounce_copy(controller, media, source, target, job)
                    .map_err(ExistingBounceError::Prepare)?,
                None,
            )
        } else {
            let saved = controller
                .saved()
                .filter(|s| s.revision == controller.live_revision())
                .ok_or(ExistingBounceError::Stale)?;
            let store = self
                .store
                .as_ref()
                .ok_or(ExistingBounceError::NoLocalBundle)?
                .plugin_state_store()
                .map_err(|_| ExistingBounceError::Unavailable)?;
            let restored =
                prepare_bus_bounce_copy_with_onepole(controller, media, source, target, job, store)
                    .map_err(ExistingBounceError::Prepare)?;
            (restored, Some((saved.revision, saved.head.clone())))
        };
        Ok(ExistingBounce {
            prepared,
            root,
            dir,
            frames,
            state_basis,
            applied: None,
            delivery: None,
            publish_uncertain: false,
        })
    }

    /// Recheck live ownership, all contributing input bytes, and the independently decoded
    /// WAV's complete hash at its actual store address. Apply through one session edit.
    /// A repeat of this ticket at the committed revision returns the same receipt. Undo,
    /// another edit or reopening invalidates it. Does not publish or save.
    ///
    /// # Errors
    /// Returns a typed no-edit result for a stale session, missing/changed blob,
    /// unsupported store, cancellation, active transport/recording, or rejected project CAS.
    pub fn adopt_existing_bounce(
        &mut self,
        ticket: &mut ExistingBounce,
        job: &ExportJob,
    ) -> Result<BounceApplied, ExistingBounceError> {
        let replay = self.verify_bounce_ticket(ticket, job)?;
        let evidence = ticket.prepared.audio().evidence();
        verify(
            &ticket.dir,
            evidence.wav_sha256,
            Some(ticket.prepared.audio().wav_bytes().len()),
            job,
        )?;
        self.commit_verified_bounce(ticket, replay, job)
    }

    fn commit_verified_bounce(
        &mut self,
        ticket: &mut ExistingBounce,
        replay: Option<BounceApplied>,
        job: &ExportJob,
    ) -> Result<BounceApplied, ExistingBounceError> {
        if let Some(receipt) = replay {
            return Ok(receipt);
        }
        let evidence = ticket.prepared.audio().evidence();
        let source_region = SourceRange::try_new(
            SourceFrame::new(0).map_err(ExistingBounceError::Project)?,
            SourceFrame::new(ticket.frames).map_err(ExistingBounceError::Project)?,
        )
        .map_err(ExistingBounceError::Project)?;
        let ids = Cell::new(None);
        let op = register::VerifiedCopy {
            digest: evidence.wav_sha256,
            lane: ticket.prepared.destination().lane,
            placement: ticket.prepared.placement(),
            playback: ClipPlayback {
                source_region,
                mapping: PlaybackMapping::Natural,
            },
            ids: &ids,
        };
        if job.cancel.is_cancelled() {
            return Err(ExistingBounceError::Cancelled);
        }
        let rev = self
            .workspace
            .session_mut()
            .apply(op, evidence.snapshot.live_revision)
            .map_err(ExistingBounceError::Project)?;
        let (asset, source, clip) = register::committed_ids(&ids);
        let receipt = BounceApplied {
            asset,
            source,
            clip,
            revision: rev,
        };
        ticket.applied = Some(receipt);
        Ok(receipt)
    }

    fn verify_bounce_ticket(
        &self,
        ticket: &ExistingBounce,
        job: &ExportJob,
    ) -> Result<Option<BounceApplied>, ExistingBounceError> {
        let session = self.workspace.session();
        let controller = session.controller();
        if job.cancel.is_cancelled() {
            return Err(ExistingBounceError::Cancelled);
        }
        if ticket.publish_uncertain {
            return Err(ExistingBounceError::Unavailable);
        }
        let (root, _) = self.bounce_store()?;
        let current_root = RootedDir::open(root).map_err(|_| ExistingBounceError::Unavailable)?;
        if directory_identity(&current_root)? != directory_identity(&ticket.root)? {
            return Err(ExistingBounceError::Stale);
        }
        let same_dir =
            directory_identity(&selected_dir(&current_root)?)? == directory_identity(&ticket.dir)?;
        if !same_dir || !ticket.prepared.same_baseline(controller) {
            return Err(ExistingBounceError::Stale);
        }
        let replay = ticket.applied;
        match replay {
            Some(receipt) if controller.live_revision() != receipt.revision => {
                return Err(ExistingBounceError::Stale);
            }
            None if !ticket.prepared.is_current(controller) => {
                return Err(ExistingBounceError::Stale);
            }
            None => project_mutation_gate(session, "adopting a bounce")
                .map_err(|_| ExistingBounceError::MutationUnavailable)?,
            Some(_) => (),
        }
        if let Some((rev, head)) = &ticket.state_basis {
            let name = ticket
                .prepared
                .audio()
                .onepole_manifest()
                .ok_or(ExistingBounceError::Stale)?;
            let store = self
                .store
                .as_ref()
                .ok_or(ExistingBounceError::NoLocalBundle)?
                .plugin_state_store()
                .map_err(|_| ExistingBounceError::Unavailable)?;
            verify_onepole_selection(&store, controller.live(), *rev, head, name)
                .map_err(|_| ExistingBounceError::Stale)?;
        }
        let mut inputs = BTreeSet::new();
        let p = controller.live();
        for clip in p
            .clips
            .values()
            .filter(|c| !c.muted && replay.is_none_or(|r| r.clip != c.id))
        {
            let source = p
                .sources
                .get(&clip.source_id)
                .ok_or(ExistingBounceError::ChangedBlob)?;
            inputs.insert(
                source
                    .content_digest
                    .parse()
                    .map_err(|_| ExistingBounceError::ChangedBlob)?,
            );
        }
        for input in inputs {
            verify(&ticket.dir, input, None, job)?;
        }
        Ok(replay)
    }
}

fn directory_identity(
    dir: &RootedDir,
) -> Result<ruviform_io_file::rooted::NodeId, ExistingBounceError> {
    dir.dir_identity()
        .map_err(|_| ExistingBounceError::Unavailable)
}

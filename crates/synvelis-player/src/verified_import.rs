//! Consumer entry for the library verified-import pipeline
//! (synvelis#86 DoD(2)): local file → root-bounded provider pin →
//! [`synvelis_library::import_verified`] → published-blob decode
//! verification → `SetSourceState` advance to `Verified` — the
//! playback gate state.
//!
//! The library pipeline verifies *byte integrity* only and commits
//! sources at [`SourceState::Imported`]; media decode verification and
//! the state advance are this entry's responsibility, so a source the
//! player cannot decode is never reported as playable. Advancing
//! stops at `Verified` — the resolver gate — rather than `Committed`:
//! one extra command would change the undo granularity of the legacy
//! `import_local` path without changing playability.
//!
//! Everything here is blocking, non-RT worker code: file I/O,
//! hashing, demuxing and project mutation run on the caller's
//! non-RT thread, never on an audio thread.

use std::path::PathBuf;

use synvelis_library::{
    AssetProvider, BlobPublisher, ImportError, ImportIntent, ImportOutcome, ImportStore,
    ImportTarget, LocalBlobDir, LocalFolderProvider, OpaqueLocator, PinnedAssetRef,
    PreparedImportBytes, ProjectBlobStore, ProviderContext, ProviderError, ProviderErrorKind,
    ProviderId, RemoteAssetRef, StagedBlobPublisher, import_verified, prepare_audio_import_bytes,
};
use synvelis_project::{
    Command, ImportId, Project, ProjectController, ProjectOp, ProjectRevision, SourceId,
    SourceState, TickTimeMapping, controller::ProjectBaselineIdentity,
};

use crate::error::ResolveError;
use crate::resolver::{checked_flac, playback_reader};
use ruviform_io_symphonia::{FlacCheckedReader, FlacIntegrity, FlacLength, FlacReceipt};
use ruviform_media_core::Fact;

use crate::blob::open_blob_verified;
use crate::error::VerifiedImportError;
use crate::import::VerifiedMedia;

/// Provider identity carried by the ephemeral per-import
/// [`LocalFolderProvider`] this entry binds to the file's parent
/// directory. The provider instance exists only for the call, but the
/// id travels inside the recorded pin and the durable manifest — a
/// constant keeps replay/resume pins identical. Exported so callers
/// driving `synvelis_library` job-recovery APIs (`inspect_imports`,
/// `rebase_import`, resume) can construct a provider that matches the
/// identity this entry recorded.
pub const VERIFIED_IMPORT_PROVIDER: ProviderId =
    ProviderId::new(0x7665_7269_6669_6564_696d_706f_7274_0001);

/// Parameters of one verified local-file import.
#[derive(Clone, Debug)]
pub struct VerifiedImportRequest {
    /// Local file to import — never itself a Source reference.
    pub path: PathBuf,
    /// Import job staging root (`<staging_root>/import-<id>/` —
    /// durable manifests enabling inspect/rebase/resume).
    pub staging_root: PathBuf,
    /// Verified media root (`<media_root>/blobs/sha256/<hex>`).
    pub media_root: PathBuf,
    /// Optional clip placement committed atomically with the import.
    pub target: Option<ImportTarget>,
    /// Import identity — `None` draws `draw_raw_id`; `Some` resumes or
    /// retries the durable manifest job with that identity.
    pub import_id: Option<ImportId>,
}

/// 固定済みアセットをプロジェクトに取り込むための入力。
#[derive(Clone, Debug)]
pub struct PinnedVerifiedImportRequest {
    /// 呼び出し元が同じプロバイダーから取得した pin。
    pub pin: PinnedAssetRef,
    /// 再開可能な import job の staging root。
    pub staging_root: PathBuf,
    /// 公開先の media root (`<media_root>/blobs/sha256/<hex>`)。
    pub media_root: PathBuf,
    /// import と同じコミットで配置するクリップ。
    pub target: Option<ImportTarget>,
    /// `None` なら採番し、`Some` なら同じ ID の job を再開する。
    pub import_id: Option<ImportId>,
}

/// Result of [`import_verified_local`] or [`import_verified_pinned`].
#[derive(Clone, Debug)]
pub struct VerifiedImportOutcome {
    /// Library pipeline receipt (blob publish + project commit +
    /// measured digest + reuse/interruption evidence).
    pub import: synvelis_library::ImportOutcome,
    /// Decode-verified media facts measured on the published blob.
    pub media: VerifiedMedia,
    /// Revision of the `SetSourceState`→`Verified` commit — `None`
    /// when the source was already at/above `Verified` (replay of an
    /// import whose state advance had already run).
    pub verified_revision: Option<ProjectRevision>,
}

/// Runs the verified consumer import for a local file.
///
/// Order of effects: provider pin → `import_verified` (durable
/// staged/verified/published/committed job) → published-blob
/// decode verification → `SetSourceState` advance to `Verified` at
/// the live `expected_revision`. The save decision stays with the
/// caller — `CommittedLive` is never reported as `SavedRevision`.
///
/// The source-file pin binds a per-call [`LocalFolderProvider`] to
/// the file's parent directory — the capability root is the
/// containing directory, the locator is the bare file name, so the
/// provider can never resolve outside it.
///
/// # Errors
/// [`VerifiedImportError`] — typed per stage: provider/pin, library
/// pipeline (stale revision, integrity conflict, publish, job state,
/// interruption), blob resolution, media decode, or the state-advance
/// commit. No variant leaves a partial project mutation — the library
/// commit is atomic and the state advance is a single `apply`.
pub fn import_verified_local(
    controller: &mut ProjectController,
    request: &VerifiedImportRequest,
    cx: &ProviderContext,
) -> Result<VerifiedImportOutcome, VerifiedImportError> {
    // ---- pin: canonical path → root-bounded provider pin ------------
    let canonical = request
        .path
        .canonicalize()
        .map_err(|e| VerifiedImportError::Io {
            detail: format!("canonicalize {}: {e}", request.path.display()),
        })?;
    let root = canonical.parent().ok_or_else(|| VerifiedImportError::Io {
        detail: format!("{} has no parent directory", canonical.display()),
    })?;
    let name = canonical
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| VerifiedImportError::Io {
            detail: format!("{} is not a UTF-8 file name", canonical.display()),
        })?;
    let provider = LocalFolderProvider::new(VERIFIED_IMPORT_PROVIDER, root)
        .map_err(VerifiedImportError::Provider)?;
    let asset = RemoteAssetRef {
        provider: VERIFIED_IMPORT_PROVIDER,
        locator: OpaqueLocator::new(name).map_err(VerifiedImportError::Provider)?,
    };
    let pin = provider
        .pin(&asset, cx)
        .map_err(VerifiedImportError::Provider)?;

    import_verified_pinned(
        controller,
        &provider,
        PinnedVerifiedImportRequest {
            pin,
            staging_root: request.staging_root.clone(),
            media_root: request.media_root.clone(),
            target: request.target,
            import_id: request.import_id,
        },
        cx,
    )
}

/// pin を使ってバイト列を検証・公開し、公開済み blob のデコードを検証する。
///
/// デコード成功後に `Imported` のソースを `Verified` に進める。
/// 非リアルタイムスレッドで実行し、プロジェクトの保存は呼び出し元が行う。
///
/// # Errors
/// import、blob の解決、デコード、または状態更新に失敗すると
/// [`VerifiedImportError`] を返す。デコード失敗時は `Imported` のまま残る。
pub fn import_verified_pinned(
    controller: &mut ProjectController,
    provider: &dyn AssetProvider,
    request: PinnedVerifiedImportRequest,
    cx: &ProviderContext,
) -> Result<VerifiedImportOutcome, VerifiedImportError> {
    // ---- pipeline: import_verified (staged→verified→published→commit)
    let import_id = request
        .import_id
        .unwrap_or_else(|| ImportId::new(controller.draw_raw_id()));
    let intent = ImportIntent {
        import_id,
        expected_project_revision: controller.live_revision(),
        source: request.pin,
        target: request.target,
    };
    let store = ImportStore::new(&request.staging_root, &request.media_root);
    let blobs = LocalBlobDir::new(store.blob_dir());
    let outcome = import_verified(
        provider,
        &intent,
        &store,
        &blobs,
        &StagedBlobPublisher,
        controller,
        cx,
    )
    .map_err(VerifiedImportError::Import)?;

    // ---- media verification: decode-verify the published blob -------
    // Runs through the same digest-kind blob layer the resolver uses,
    // so a source whose bytes cannot decode is never advanced.
    let digest = outcome.content_digest.to_string();
    let media = verify_blob_media(
        &request.media_root,
        &digest,
        outcome.commit.source_id,
        outcome.byte_len,
        format!(
            "{} dirsync={:?}",
            outcome.blob.durability, outcome.blob.directory_sync
        ),
        cx,
    )?;
    cx.check_interrupts()
        .map_err(VerifiedImportError::Provider)?;

    // ---- state advance: Imported → Verified --------------------------
    // `SetSourceState` is strictly one-stage-forward; a replay whose
    // source is already at/above `Verified` skips the op instead of
    // re-committing (mid-entry-crash resume still advances).
    let source_id = outcome.commit.source_id;
    let state = controller.live().sources.get(&source_id).map(|s| s.state);
    let verified_revision = if state == Some(SourceState::Imported) {
        Some(
            controller
                .apply(Command {
                    expected_revision: controller.live_revision(),
                    op: ProjectOp::SetSourceState {
                        source_id,
                        state: SourceState::Verified,
                    },
                })
                .map_err(|source| VerifiedImportError::CommitRejected { source })?,
        )
    } else {
        None
    };

    Ok(VerifiedImportOutcome {
        import: outcome,
        media,
        verified_revision,
    })
}

fn media_error(error: ResolveError) -> VerifiedImportError {
    match error {
        ResolveError::UnsupportedCodec { detail, .. } => {
            VerifiedImportError::UnsupportedCodec { detail }
        }
        ResolveError::Corrupt { detail } => VerifiedImportError::Corrupt { detail },
        err => VerifiedImportError::Resolve(err),
    }
}

fn corrupt(error: impl std::fmt::Display) -> VerifiedImportError {
    VerifiedImportError::Corrupt {
        detail: error.to_string(),
    }
}

// Packet CRCs and optional PCM MD5 are checked on native integer frames,
// separately from the canonical playback pass. No length-based allocation.
fn check_native(
    mut reader: FlacCheckedReader,
    cx: &ProviderContext,
) -> Result<FlacReceipt, VerifiedImportError> {
    loop {
        cx.check_interrupts()
            .map_err(VerifiedImportError::Provider)?;
        if reader.decode_next().map_err(corrupt)?.is_none() {
            break;
        }
    }
    let receipt = reader.finish().map_err(corrupt)?;
    if receipt.measured_frames == 0
        || !matches!(
            receipt.length,
            FlacLength::Matched | FlacLength::Unspecified
        )
        || !matches!(
            receipt.integrity,
            FlacIntegrity::Verified | FlacIntegrity::Unspecified
        )
    {
        return Err(corrupt("invalid FLAC length or PCM checksum"));
    }
    Ok(receipt)
}

/// Decode through the actual resolver's canonical playback entry.
fn verify_blob_media(
    media_root: &std::path::Path,
    digest: &str,
    id: SourceId,
    byte_len: u64,
    durability: String,
    cx: &ProviderContext,
) -> Result<VerifiedMedia, VerifiedImportError> {
    let mut file = open_blob_verified(media_root, digest)
        .map_err(VerifiedImportError::Resolve)?
        .file;
    let observed_len = file.metadata().map_err(corrupt)?.len();
    if observed_len != byte_len {
        return Err(corrupt("published blob length differs from byte receipt"));
    }
    let flac = checked_flac(&mut file, id)
        .map_err(media_error)?
        .map(|reader| check_native(reader, cx))
        .transpose()?;
    let mut reader =
        playback_reader(file, id, flac.as_ref().map(|v| &v.facts)).map_err(media_error)?;
    let canonical = reader.metadata().canonical;
    let declared = match flac.map_or(reader.metadata().frame_count, |v| v.facts.total) {
        Fact::Known(frames) => Some(frames),
        _ => None,
    };
    let channels = canonical.layout.channels() as usize;
    let mut bufs: Vec<Vec<f32>> = vec![vec![0.0; 4096]; channels];
    let mut frames = 0_u64;
    loop {
        cx.check_interrupts()
            .map_err(VerifiedImportError::Provider)?;
        let mut views: Vec<&mut [f32]> = bufs.iter_mut().map(Vec::as_mut_slice).collect();
        let out =
            reader
                .read_planar(&mut views, 4096)
                .map_err(|e| VerifiedImportError::Corrupt {
                    detail: e.to_string(),
                })?;
        frames = frames
            .checked_add(out.frames as u64)
            .ok_or_else(|| corrupt("frame count overflow"))?;
        if out.eof {
            break;
        }
        if out.frames == 0 {
            return Err(corrupt("decoder made no progress"));
        }
    }
    if flac.is_some_and(|v| v.measured_frames != frames) {
        return Err(corrupt("native/canonical FLAC length mismatch"));
    }
    Ok(VerifiedMedia {
        digest: digest.to_owned(),
        byte_len,
        frames,
        channels: canonical.layout.channels(),
        sample_rate: canonical.sample_rate.get(),
        declared_frames: declared,
        container: reader.metadata().container.format.name().to_owned(),
        codec: if flac.is_some() { "flac" } else { "pcm" }.into(),
        // Honest publish evidence, never the requested level —
        // DirectorySync::Unsupported (Windows) is recorded, not hidden.
        durability,
    })
}

/// An opaque, process-local audio placement receipt. Only the actual
/// non-RT media decoder can construct it; callers cannot deserialize
/// a claimed decode result or alter its retained byte-publication lease.
pub struct PreparedAudioClipImport {
    bytes: PreparedImportBytes,
    media: VerifiedMedia,
    baseline: ProjectBaselineIdentity,
    revision: ProjectRevision,
    cx: ProviderContext,
}

impl std::fmt::Debug for PreparedAudioClipImport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedAudioClipImport")
            .field("bytes", &self.bytes)
            .field("media", &self.media)
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

impl PreparedAudioClipImport {
    /// Decoded media facts from the verified published object.
    #[must_use]
    pub const fn media(&self) -> &VerifiedMedia {
        &self.media
    }

    /// Consume the worker receipt on the live controller. Exact owner,
    /// revision, cancellation, target and canonical blob are rechecked.
    ///
    /// # Errors
    /// A stale/foreign owner, cancelled or expired work, invalid target,
    /// or changed manifest/blob is rejected without publishing project state.
    pub fn commit(
        self,
        store: &ImportStore,
        controller: &mut ProjectController,
        current_cx: &ProviderContext,
    ) -> Result<ImportOutcome, ImportError> {
        self.cx.check_interrupts()?;
        current_cx.check_interrupts()?;
        if !self.baseline.matches(controller) || self.cx.principal != current_cx.principal {
            return Err(ImportError::JobState {
                detail: "audio placement owner changed before commit".into(),
            });
        }
        if controller.live_revision() != self.revision {
            return Err(ImportError::StaleRevision {
                expected: self.revision.0,
                actual: controller.live_revision().0,
            });
        }
        validate_audio_geometry(controller.live(), self.bytes.target(), &self.media)?;
        self.bytes.commit_decoded_audio(store, controller, &self.cx)
    }
}

/// Stage, verify, publish and decode an explicit audio placement, without
/// mutating a project. The reservation controller is a detached snapshot
/// in the async product path; its baseline argument is the live owner's
/// process-local identity captured before dispatch. The verified receipt
/// is never manufactured from a manifest stage or provider metadata.
///
/// # Errors
/// Byte/publish/decode failure, cancellation, empty or out-of-range source
/// geometry, or invalid target. Published bytes remain manifest-protected.
#[allow(clippy::too_many_arguments)]
pub fn prepare_audio_clip_import(
    provider: &dyn AssetProvider,
    intent: &ImportIntent,
    store: &ImportStore,
    blobs: &dyn ProjectBlobStore,
    publisher: &dyn BlobPublisher,
    reservation: &mut ProjectController,
    baseline: ProjectBaselineIdentity,
    cx: &ProviderContext,
) -> Result<PreparedAudioClipImport, ImportError> {
    let revision = reservation.live_revision();
    let bytes =
        prepare_audio_import_bytes(provider, intent, store, blobs, publisher, reservation, cx)?;
    let digest = bytes.content_digest().to_string();
    let media = verify_blob_media(
        bytes.media_root(),
        &digest,
        bytes.source_id(),
        bytes.byte_len(),
        bytes.durability(),
        cx,
    )
    .map_err(audio_import_error)?;
    validate_audio_geometry(reservation.live(), bytes.target(), &media)?;
    cx.check_interrupts()?;
    Ok(PreparedAudioClipImport {
        bytes,
        media,
        baseline,
        revision,
        cx: cx.clone(),
    })
}

fn audio_import_error(error: VerifiedImportError) -> ImportError {
    match error {
        VerifiedImportError::Provider(e) => ImportError::Provider(e),
        VerifiedImportError::Import(e) => e,
        VerifiedImportError::Resolve(ResolveError::HashMismatch { expected, actual }) => {
            ImportError::IntegrityMismatch {
                detail: format!("audio blob measures {actual}, expected {expected}"),
            }
        }
        VerifiedImportError::UnsupportedCodec { detail } => {
            ProviderError::new(ProviderErrorKind::UnsupportedCapability, detail).into()
        }
        other => ProviderError::new(ProviderErrorKind::InvalidMedia, other.to_string()).into(),
    }
}

fn invalid_geometry(detail: impl Into<String>) -> ImportError {
    ProviderError::new(ProviderErrorKind::InvalidMedia, detail).into()
}

fn validate_audio_geometry(
    project: &Project,
    target: ImportTarget,
    media: &VerifiedMedia,
) -> Result<(), ImportError> {
    if !project.tracks.contains_key(&target.track_id)
        || project
            .lanes
            .get(&target.lane_id)
            .is_none_or(|lane| lane.track_id != target.track_id)
    {
        return Err(ProviderError::new(
            ProviderErrorKind::InvalidRequest,
            "audio placement target lane does not belong to the selected track",
        )
        .into());
    }
    if media.frames == 0 || media.declared_frames.is_some_and(|n| n != media.frames) {
        return Err(invalid_geometry(
            "audio has zero frames or inconsistent declared length",
        ));
    }
    let start = u64::try_from(target.playback.source_region.start().value())
        .map_err(|_| invalid_geometry("negative source start"))?;
    let end = u64::try_from(target.playback.source_region.end().value())
        .map_err(|_| invalid_geometry("negative source end"))?;
    if start >= end || end > media.frames {
        return Err(invalid_geometry(format!(
            "source window [{start}, {end}) exceeds decoded {} frames",
            media.frames,
        )));
    }
    let map =
        TickTimeMapping::new(&project.tempo_map).map_err(|e| invalid_geometry(e.to_string()))?;
    let resolved = target
        .placement
        .resolve(&target.playback, Some(&map), media.sample_rate)
        .map_err(|e| invalid_geometry(e.to_string()))?;
    if resolved.media_span.start().value() >= resolved.media_span.end().value() {
        return Err(invalid_geometry(
            "audio placement extent resolves to zero frames",
        ));
    }
    Ok(())
}

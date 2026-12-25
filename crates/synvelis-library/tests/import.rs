//! ALIB-02 streaming verified-import tests (Synvelis #86).
//!
//! Covers the slice acceptance criteria: bounded-memory streaming,
//! SHA-256 namespace, replay idempotency/conflict, staged fault
//! recovery, stale-revision + explicit rebase, target validation,
//! honest publish trichotomy, rootless GC refusal, and live-vs-saved
//! separation. Mock/double publishers prove *classification* only —
//! they are never durability evidence.

mod common;

use std::fs;
use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ruviform_io_file::{DurabilityEvidence, PublishEffect, PublishFailureKind, PublishPhase};
use synvelis_library::{
    AccessMode, AssetProvider, BlobMaterialization, BlobObject, BlobPublishError,
    BlobPublishFailure, BlobPublisher, CancellationToken, Capability, ContentDigest,
    DigestAlgorithm, DirectorySync, FetchClaims, FetchCompletion, FetchSlot, ImportError,
    ImportIntent, ImportManifest, ImportRecoveryError, ImportStage, ImportStore, ImportTarget,
    LocalBlobDir, LocalFolderProvider, ObjectIdentity, PinCapability, PinnedAssetRef, PinnedRead,
    ProjectBlobStore, ProviderCapabilities, ProviderContext, ProviderError, ProviderErrorKind,
    ProviderId, ProviderKind, RemoteAssetRef, StagedBlobPublisher, StrongRevisionToken,
    VerificationPolicy, gc_orphans, import_verified, inspect_imports, read_import_recovery,
    rebase_import,
};
use synvelis_project::{
    ClipExtent, ClipPlacement, ClipPlayback, Command, CounterIdGenerator, ImportId,
    MusicalDuration, MusicalTick, PlaybackMapping, Project, ProjectController, ProjectId,
    ProjectOp, ProjectRevision, SourceFrame, SourceRange, SourceState, TrackId,
};

use common::{TempTree, aref, cx, loc, pid};

fn sha256_of(bytes: &[u8]) -> ContentDigest {
    use sha2::Digest as _;
    ContentDigest::new(DigestAlgorithm::Sha256, &sha2::Sha256::digest(bytes))
}

fn store(tree: &TempTree) -> ImportStore {
    ImportStore::new(tree.join("staging"), tree.join("media"))
}

fn blobs(tree: &TempTree) -> LocalBlobDir {
    LocalBlobDir::new(store(tree).blob_dir())
}

fn controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(1), "p"),
        Box::new(CounterIdGenerator::new(1)),
    )
}

fn intent(
    provider: &LocalFolderProvider,
    import_raw: u128,
    locator: &str,
    rev: u64,
) -> ImportIntent {
    let asset = aref(pid(1), locator);
    let pin = provider.pin(&asset, &cx()).expect("pin");
    ImportIntent {
        import_id: ImportId::new(import_raw),
        expected_project_revision: ProjectRevision(rev),
        source: pin,
        target: None,
    }
}

fn run(
    provider: &LocalFolderProvider,
    it: &ImportIntent,
    tree: &TempTree,
    c: &mut ProjectController,
) -> Result<synvelis_library::ImportOutcome, ImportError> {
    import_verified(
        provider,
        it,
        &store(tree),
        &blobs(tree),
        &StagedBlobPublisher,
        c,
        &cx(),
    )
}

// ── happy path: stream → verify → publish → commit ───────────────

#[test]
fn import_streams_verifies_publishes_and_commits() {
    let tree = TempTree::new("imp-happy");
    // Opaque non-media bytes (invalid UTF-8, NULs) must survive
    // byte-for-byte — the pipeline treats content as opaque.
    let mut payload = Vec::with_capacity(300_000);
    for i in 0..300_000u32 {
        payload.push(u8::try_from((i.wrapping_mul(2_654_435_761) >> 13) & 0xff).unwrap());
    }
    payload.extend_from_slice(&[
        0x00, 0xff, 0xfe, 0x80, b'n', b'o', b't', b'-', b'm', b'e', b'd', b'i', b'a',
    ]);
    tree.write("media.bin", &payload);
    let provider = LocalFolderProvider::new(pid(1), tree.path()).unwrap();
    let mut c = controller();
    let it = intent(&provider, 7, "media.bin", 0);

    let out = run(&provider, &it, &tree, &mut c).expect("import");

    // SHA-256 identity + namespace path.
    let digest = sha256_of(&payload);
    assert_eq!(out.content_digest, digest);
    assert_eq!(out.byte_len, payload.len() as u64);
    assert_eq!(out.blob.identity.as_str(), digest.to_string());
    assert_eq!(
        out.blob.destination.parent().unwrap().file_name().unwrap(),
        "sha256"
    );
    assert_eq!(out.blob.destination, store(&tree).blob_path(&digest));
    assert_eq!(out.blob.materialized, BlobMaterialization::Created);
    assert_eq!(out.source_state, SourceState::Imported);
    assert!(!out.reused);
    // Provenance: provider id + pin object identity survive.
    assert_eq!(it.source.asset.provider, pid(1));
    assert_eq!(it.source.object_identity, out.blob.identity);

    // Blob readable through the project blob port under the
    // "sha256:<hex>" identity → blobs/sha256/<hex> path.
    let obj = blobs(&tree).open(&out.blob.identity).expect("blob open");
    assert_eq!(obj.byte_len, payload.len() as u64);
    let mut got = Vec::new();
    obj.reader.take(1 << 20).read_to_end(&mut got).unwrap();
    assert_eq!(got, payload);

    // Project boundary: typed ids, applied-import receipt, source
    // state Imported — never Saved.
    let live = c.live();
    assert!(live.assets.contains_key(&out.commit.asset_id));
    assert!(live.sources.contains_key(&out.commit.source_id));
    let applied = live.applied_imports.get(&it.import_id).expect("applied");
    assert_eq!(applied.content_hash, digest.to_string());
    assert_eq!(applied.asset_id, out.commit.asset_id);
    assert_eq!(applied.source_id, out.commit.source_id);
    assert_eq!(
        live.sources[&out.commit.source_id].state,
        SourceState::Imported
    );
    // Live commit advanced the live revision but saved() stays None —
    // CommittedLive never implies SavedRevision/HEAD.
    assert_eq!(out.commit.revision, c.live_revision());
    assert!(c.saved().is_none());
    // inspect_imports reports the committed job.
    let jobs = inspect_imports(&store(&tree), live).unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].stage, ImportStage::Committed);
    assert!(jobs[0].applied);
}

// ── replay idempotency + conflict ────────────────────────────────

#[test]
fn replay_same_import_is_idempotent() {
    let tree = TempTree::new("imp-replay");
    tree.write("a.bin", b"replay-bytes");
    let provider = LocalFolderProvider::new(pid(1), tree.path()).unwrap();
    let mut c = controller();
    let it = intent(&provider, 11, "a.bin", 0);

    let first = run(&provider, &it, &tree, &mut c).expect("first");
    let assets = c.live().assets.len();
    let sources = c.live().sources.len();

    let second = run(&provider, &it, &tree, &mut c).expect("replay");
    assert!(second.reused);
    assert_eq!(second.commit.asset_id, first.commit.asset_id);
    assert_eq!(second.commit.source_id, first.commit.source_id);
    assert_eq!(second.content_digest, first.content_digest);
    assert_eq!(c.live().assets.len(), assets);
    assert_eq!(c.live().sources.len(), sources);
    assert_eq!(c.live().applied_imports.len(), 1);
}

#[test]
fn generic_import_applied_replay_rejects_corrupt_blob_without_mutation() {
    let tree = TempTree::new("imp-applied-corrupt");
    let payload = b"\0generic-opaque-bytes";
    tree.write("a.bin", payload);
    let provider = LocalFolderProvider::new(pid(1), tree.path()).unwrap();
    let mut c = controller();
    let it = intent(&provider, 340, "a.bin", 0);
    let first = run(&provider, &it, &tree, &mut c).unwrap();
    let revision = c.live_revision();
    let project = c.live().clone();
    let history = c.history_states().cloned().collect::<Vec<_>>();
    let manifest = store(&tree)
        .staging_dir(it.import_id)
        .join("import-manifest.json");
    let original_manifest = fs::read(&manifest).unwrap();
    let mut same_size = payload.to_vec();
    same_size[0] ^= 0xff;
    let mut longer = payload.to_vec();
    longer.push(0);
    for wrong in [
        same_size.as_slice(),
        longer.as_slice(),
        &payload[..payload.len() - 1],
    ] {
        fs::write(&first.blob.destination, wrong).unwrap();
        let result = run(&provider, &it, &tree, &mut c);
        assert!(
            matches!(&result, Err(ImportError::IntegrityMismatch { .. })),
            "applied replay must reject corrupted canonical bytes, got {result:?}"
        );
        assert_eq!(fs::read(&first.blob.destination).unwrap(), wrong);
        assert_eq!(fs::read(&manifest).unwrap(), original_manifest);
        assert_eq!(c.live_revision(), revision);
        assert_eq!(c.live(), &project);
        assert_eq!(c.history_states().cloned().collect::<Vec<_>>(), history);
    }
    fs::write(&first.blob.destination, payload).unwrap();
    let replay = run(&provider, &it, &tree, &mut c).unwrap();
    assert!(replay.reused);
    assert_eq!(replay.content_digest, sha256_of(payload));
    assert_eq!(replay.commit.asset_id, first.commit.asset_id);
    assert_eq!(replay.commit.source_id, first.commit.source_id);
    assert_eq!(replay.source_state, SourceState::Imported);
    assert_eq!(c.live_revision(), revision);
    assert_eq!(c.live(), &project);
    assert_eq!(c.history_states().cloned().collect::<Vec<_>>(), history);
}

#[test]
fn generic_import_manifestless_replay_repairs_absent_blob() {
    let tree = TempTree::new("imp-manifestless-missing");
    let payload = b"\0repairable-generic-replay";
    tree.write("a.bin", payload);
    let provider = LocalFolderProvider::new(pid(1), tree.path()).unwrap();
    let mut c = controller();
    let it = intent(&provider, 341, "a.bin", 0);
    let first = run(&provider, &it, &tree, &mut c).unwrap();
    let revision = c.live_revision();
    let project = c.live().clone();
    let history = c.history_states().cloned().collect::<Vec<_>>();

    // Model a previous removal of our own committed staging in this
    // disposable fixture. This is not a claim about production GC.
    fs::remove_dir_all(store(&tree).staging_dir(it.import_id)).unwrap();
    fs::remove_file(&first.blob.destination).unwrap();
    let repaired = run(&provider, &it, &tree, &mut c).unwrap();
    assert!(repaired.reused);
    assert_eq!(repaired.blob.materialized, BlobMaterialization::Created);
    assert_eq!(fs::read(&first.blob.destination).unwrap(), payload);
    assert_eq!(repaired.content_digest, sha256_of(payload));
    assert_eq!(repaired.byte_len, payload.len() as u64);
    assert_eq!(repaired.commit.asset_id, first.commit.asset_id);
    assert_eq!(repaired.commit.source_id, first.commit.source_id);
    assert_eq!(repaired.source_state, SourceState::Imported);
    assert_eq!(c.live_revision(), revision);
    assert_eq!(c.live(), &project);
    assert_eq!(c.history_states().cloned().collect::<Vec<_>>(), history);

    fs::remove_dir_all(store(&tree).staging_dir(it.import_id)).unwrap();
    let reused = run(&provider, &it, &tree, &mut c).unwrap();
    assert!(reused.reused);
    assert_eq!(reused.blob.materialized, BlobMaterialization::Reused);
    assert_eq!(fs::read(&first.blob.destination).unwrap(), payload);
    assert_eq!(reused.commit.asset_id, first.commit.asset_id);
    assert_eq!(reused.commit.source_id, first.commit.source_id);
    assert_eq!(c.live_revision(), revision);
    assert_eq!(c.live(), &project);
    assert_eq!(c.history_states().cloned().collect::<Vec<_>>(), history);
}

#[test]
fn generic_import_manifestless_replay_refuses_wrong_blob() {
    let tree = TempTree::new("imp-manifestless-corrupt");
    let payload = b"opaque-replay-bytes";
    tree.write("a.bin", payload);
    let provider = LocalFolderProvider::new(pid(1), tree.path()).unwrap();
    let mut c = controller();
    let it = intent(&provider, 342, "a.bin", 0);
    let first = run(&provider, &it, &tree, &mut c).unwrap();
    let revision = c.live_revision();
    let project = c.live().clone();
    let history = c.history_states().cloned().collect::<Vec<_>>();
    fs::remove_dir_all(store(&tree).staging_dir(it.import_id)).unwrap();
    let mut wrong = payload.to_vec();
    wrong[0] ^= 0xff;
    fs::write(&first.blob.destination, &wrong).unwrap();
    let result = run(&provider, &it, &tree, &mut c);
    assert!(
        matches!(&result, Err(ImportError::IntegrityMismatch { .. })),
        "manifestless replay must reverify canonical bytes, got {result:?}"
    );
    assert_eq!(fs::read(&first.blob.destination).unwrap(), wrong);
    assert_eq!(c.live_revision(), revision);
    assert_eq!(c.live(), &project);
    assert_eq!(c.history_states().cloned().collect::<Vec<_>>(), history);
    let recovered = read_import_recovery(&store(&tree), it.import_id).unwrap();
    assert_ne!(recovered.manifest.stage, ImportStage::Committed);
}

#[test]
fn generic_import_published_resume_checks_bytes_before_only_commit() {
    let payload = b"published-opaque-before-bitrot";
    let (tree, provider, mut c, it) = published_stale_fixture("imp-published-bitrot", 343, payload);
    let store = store(&tree);
    rebase_import(&store, it.import_id, c.live_revision(), c.live()).unwrap();
    let revision = c.live_revision();
    let project = c.live().clone();
    let history = c.history_states().cloned().collect::<Vec<_>>();
    let path = store.blob_path(&sha256_of(payload));
    let manifest = store.staging_dir(it.import_id).join("import-manifest.json");
    let original_manifest = fs::read(&manifest).unwrap();
    let mut wrong = payload.to_vec();
    wrong[0] ^= 0xff;
    fs::write(&path, &wrong).unwrap();
    let result = run(&provider, &it, &tree, &mut c);
    assert!(
        matches!(&result, Err(ImportError::IntegrityMismatch { .. })),
        "pre-commit must reverify published bytes, got {result:?}"
    );
    assert_eq!(fs::read(&path).unwrap(), wrong);
    assert_eq!(fs::read(&manifest).unwrap(), original_manifest);
    assert_eq!(c.live_revision(), revision);
    assert_eq!(c.live(), &project);
    assert_eq!(c.history_states().cloned().collect::<Vec<_>>(), history);

    // Only an actually missing destination can be republished from the
    // still-owned staged object. Never overwrite a wrong occupant.
    fs::remove_file(&path).unwrap();
    let committed = run(&provider, &it, &tree, &mut c).unwrap();
    assert!(!committed.reused);
    assert_eq!(committed.blob.materialized, BlobMaterialization::Created);
    assert_eq!(fs::read(&path).unwrap(), payload);
    assert_eq!(committed.content_digest, sha256_of(payload));
    assert_eq!(committed.source_state, SourceState::Imported);
    assert_eq!(c.live_revision(), ProjectRevision(revision.0 + 1));
    assert_eq!(c.history_states().count(), history.len() + 1);
    assert_eq!(c.live().applied_imports.len(), 1);
    assert_eq!(c.live().assets.len(), 1);
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &project);
}

#[test]
fn same_import_id_different_content_is_conflict() {
    let tree = TempTree::new("imp-conflict");
    tree.write("a.bin", b"content-a");
    tree.write("b.bin", b"content-b-different");
    let provider = LocalFolderProvider::new(pid(1), tree.path()).unwrap();
    let mut c = controller();
    let first = intent(&provider, 21, "a.bin", 0);
    run(&provider, &first, &tree, &mut c).expect("first");

    // Same ImportId, different pin → integrity conflict, and the
    // conflict is detected before any duplicate registration.
    let second = intent(&provider, 21, "b.bin", c.live_revision().0);
    let err = run(&provider, &second, &tree, &mut c).unwrap_err();
    assert!(
        matches!(
            err,
            ImportError::IntegrityConflict { .. } | ImportError::Provider(_)
        ),
        "unexpected error: {err:?}"
    );
    assert_eq!(c.live().applied_imports.len(), 1);
}

// ── bounded memory: tiny chunks, larger payload ─────────────────

/// A reader that yields at most `chunk` bytes per `read` — proves the
/// pipeline never assumes provider chunk sizes and holds only its
/// fixed buffers.
struct TinyReader {
    data: Vec<u8>,
    pos: usize,
    chunk: usize,
}

impl Read for TinyReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.chunk.min(buf.len()).min(self.data.len() - self.pos);
        buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

/// Minimal scripted provider: serves `bytes` through `TinyReader`.
/// Its completion slot is never recorded — the pipeline must not
/// depend on provider-side completion for its own verification.
struct ScriptedProvider {
    id: ProviderId,
    bytes: Vec<u8>,
    chunk: usize,
    digest_override: Option<ContentDigest>,
}

impl ScriptedProvider {
    fn caps() -> ProviderCapabilities {
        let unsup = || Capability::Unsupported {
            reason: synvelis_library::UnsupportedReason::NotSupportedByBackend,
        };
        ProviderCapabilities {
            browse: unsup(),
            stat: unsup(),
            search: unsup(),
            pin: PinCapability::ConditionalStrong,
            range_read: unsup(),
            preview: unsup(),
            fetch: Capability::Supported,
            checksum_hint: Capability::Supported,
            access: AccessMode::ReadOnly,
        }
    }

    fn pin_for(&self) -> PinnedAssetRef {
        let digest = self
            .digest_override
            .clone()
            .unwrap_or_else(|| sha256_of(&self.bytes));
        PinnedAssetRef {
            asset: RemoteAssetRef {
                provider: self.id,
                locator: loc("scripted"),
            },
            proof: synvelis_library::PinProof::ConditionalStrong {
                token: StrongRevisionToken::ContentHash {
                    digest: digest.clone(),
                },
            },
            object_identity: ObjectIdentity::new("scripted-obj").unwrap(),
            expected_size: Some(self.bytes.len() as u64),
            digest_hint: Some(digest),
        }
    }
}

impl AssetProvider for ScriptedProvider {
    fn id(&self) -> ProviderId {
        self.id
    }
    fn kind(&self) -> ProviderKind {
        ProviderKind::LocalFolder
    }
    fn capabilities(&self, _asset: Option<&RemoteAssetRef>) -> ProviderCapabilities {
        Self::caps()
    }
    fn browse(
        &self,
        _req: &synvelis_library::BrowseRequest,
        _cx: &ProviderContext,
    ) -> Result<synvelis_library::BrowsePage, ProviderError> {
        Err(ProviderError::unsupported("browse", "scripted"))
    }
    fn stat(
        &self,
        _asset: &RemoteAssetRef,
        _cx: &ProviderContext,
    ) -> Result<synvelis_library::AssetStat, ProviderError> {
        Err(ProviderError::unsupported("stat", "scripted"))
    }
    fn pin(
        &self,
        _asset: &RemoteAssetRef,
        _cx: &ProviderContext,
    ) -> Result<PinnedAssetRef, ProviderError> {
        Ok(self.pin_for())
    }
    fn open_pinned(
        &self,
        pin: &PinnedAssetRef,
        _cx: &ProviderContext,
    ) -> Result<PinnedRead, ProviderError> {
        if pin.object_identity.as_str() != "scripted-obj" {
            return Err(ProviderError::new(
                ProviderErrorKind::InvalidRequest,
                "foreign pin",
            ));
        }
        Ok(PinnedRead {
            reader: Box::new(TinyReader {
                data: self.bytes.clone(),
                pos: 0,
                chunk: self.chunk,
            }),
            claims: FetchClaims {
                object_identity: pin.object_identity.clone(),
                expected_size: Some(self.bytes.len() as u64),
                verification: VerificationPolicy::Unverified,
            },
            completion: FetchCompletion::new(Arc::new(FetchSlot::new())),
        })
    }
}

#[test]
fn bounded_memory_streaming_with_tiny_chunks() {
    let tree = TempTree::new("imp-bounded");
    // ~1 MiB of deterministic pseudo-random bytes — far beyond any
    // fixed pipeline buffer, delivered 7 bytes at a time.
    let mut bytes = Vec::with_capacity(1 << 20);
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    while bytes.len() < (1 << 20) {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        bytes.extend_from_slice(&state.to_le_bytes());
    }
    bytes.truncate(1 << 20);
    let provider = ScriptedProvider {
        id: pid(3),
        bytes,
        chunk: 7,
        digest_override: None,
    };
    let mut c = controller();
    let pin = provider.pin_for();
    let it = ImportIntent {
        import_id: ImportId::new(31),
        expected_project_revision: ProjectRevision(0),
        source: pin,
        target: None,
    };
    let out = import_verified(
        &provider,
        &it,
        &store(&tree),
        &blobs(&tree),
        &StagedBlobPublisher,
        &mut c,
        &cx(),
    )
    .expect("bounded import");
    assert_eq!(out.byte_len, 1 << 20);
    assert_eq!(out.content_digest, sha256_of(&provider.bytes));
    // The published blob round-trips byte-exact.
    let obj = blobs(&tree).open(&out.blob.identity).unwrap();
    let mut reader = obj.reader;
    let mut got = Vec::new();
    reader.read_to_end(&mut got).unwrap();
    assert_eq!(got.len(), 1 << 20);
    assert_eq!(got, provider.bytes);
}

// ── integrity failures ───────────────────────────────────────────

/// Uses a real Local Folder read and completion. Only its provider-opaque
/// identity claim is changed; the bytes, digest, length and terminal outcome
/// are supplied by the production reader.
struct ObjectIdentityMismatchProvider {
    inner: LocalFolderProvider,
    mismatch: IdentityMismatch,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum IdentityMismatch {
    Claim,
    Receipt,
}

impl AssetProvider for ObjectIdentityMismatchProvider {
    fn id(&self) -> ProviderId {
        self.inner.id()
    }

    fn kind(&self) -> ProviderKind {
        self.inner.kind()
    }

    fn capabilities(&self, asset: Option<&RemoteAssetRef>) -> ProviderCapabilities {
        self.inner.capabilities(asset)
    }

    fn browse(
        &self,
        req: &synvelis_library::BrowseRequest,
        cx: &ProviderContext,
    ) -> Result<synvelis_library::BrowsePage, ProviderError> {
        self.inner.browse(req, cx)
    }

    fn stat(
        &self,
        asset: &RemoteAssetRef,
        cx: &ProviderContext,
    ) -> Result<synvelis_library::AssetStat, ProviderError> {
        self.inner.stat(asset, cx)
    }

    fn pin(
        &self,
        asset: &RemoteAssetRef,
        cx: &ProviderContext,
    ) -> Result<PinnedAssetRef, ProviderError> {
        let mut pin = self.inner.pin(asset, cx)?;
        pin.object_identity = ObjectIdentity::new("opaque:requested-catalog-entry")?;
        Ok(pin)
    }

    fn open_pinned(
        &self,
        pin: &PinnedAssetRef,
        cx: &ProviderContext,
    ) -> Result<PinnedRead, ProviderError> {
        let actual = self.inner.pin(&pin.asset, cx)?;
        let mut opened = self.inner.open_pinned(&actual, cx)?;
        if self.mismatch == IdentityMismatch::Receipt {
            // Opening agrees with the pin. The real reader's terminal
            // receipt still names its own distinct object.
            opened.claims.object_identity = pin.object_identity.clone();
        }
        Ok(opened)
    }
}

fn assert_object_identity_mismatch_never_publishes(mismatch: IdentityMismatch, expected: &str) {
    const PAYLOAD: &[u8] = b"identical bytes and strong digest are not an object identity";
    let tree = TempTree::new("imp-provider-object-identity");
    tree.write("media.bin", PAYLOAD);
    let provider = ObjectIdentityMismatchProvider {
        inner: LocalFolderProvider::new(pid(1), tree.path()).unwrap(),
        mismatch,
    };
    let mut controller = controller();
    let it = ImportIntent {
        import_id: ImportId::new(43),
        expected_project_revision: controller.live_revision(),
        source: provider.pin(&aref(pid(1), "media.bin"), &cx()).unwrap(),
        target: None,
    };
    let store = store(&tree);
    let error = import_verified(
        &provider,
        &it,
        &store,
        &blobs(&tree),
        &StagedBlobPublisher,
        &mut controller,
        &cx(),
    )
    .unwrap_err();
    assert!(
        matches!(error, ImportError::IntegrityMismatch { ref detail } if detail == expected),
        "unexpected error: {error:?}",
    );
    let digest = sha256_of(PAYLOAD);
    assert_eq!(it.source.digest_hint, Some(digest.clone()));
    assert_eq!(controller.live_revision(), ProjectRevision(0));
    assert_eq!(controller.live().assets.len(), 0);
    assert_eq!(controller.live().sources.len(), 0);
    assert_eq!(controller.live().applied_imports.len(), 0);
    assert!(!store.blob_path(&digest).exists());
    let rows = inspect_imports(&store, controller.live()).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].stage, ImportStage::Started);
    assert!(!rows[0].applied);
    let staged = store.staging_dir(it.import_id).join("source.bin");
    if mismatch == IdentityMismatch::Receipt {
        assert_eq!(fs::read(staged).unwrap(), PAYLOAD);
    } else {
        assert!(!staged.exists());
    }
}

#[test]
fn provider_claim_must_name_pinned_identity_before_staging() {
    assert_object_identity_mismatch_never_publishes(
        IdentityMismatch::Claim,
        "provider claim does not match the pinned object identity",
    );
}

#[test]
fn provider_terminal_receipt_must_name_pinned_identity_before_publishing() {
    assert_object_identity_mismatch_never_publishes(
        IdentityMismatch::Receipt,
        "provider receipt does not match the pinned object identity",
    );
}

#[test]
fn digest_mismatch_is_integrity_error() {
    let tree = TempTree::new("imp-digest");
    let provider = ScriptedProvider {
        id: pid(3),
        bytes: b"real-bytes".to_vec(),
        chunk: 4096,
        digest_override: Some(sha256_of(b"different-bytes")),
    };
    let mut c = controller();
    let it = ImportIntent {
        import_id: ImportId::new(41),
        expected_project_revision: ProjectRevision(0),
        source: provider.pin_for(),
        target: None,
    };
    let err = import_verified(
        &provider,
        &it,
        &store(&tree),
        &blobs(&tree),
        &StagedBlobPublisher,
        &mut c,
        &cx(),
    )
    .unwrap_err();
    assert!(
        matches!(err, ImportError::IntegrityMismatch { .. }),
        "unexpected: {err:?}"
    );
    // Nothing committed.
    assert_eq!(c.live().applied_imports.len(), 0);
    assert_eq!(c.live().assets.len(), 0);
}

#[test]
fn size_mismatch_is_integrity_error() {
    let tree = TempTree::new("imp-size");
    let provider = ScriptedProvider {
        id: pid(3),
        bytes: b"size-mismatch-bytes".to_vec(),
        chunk: 4096,
        digest_override: None,
    };
    let mut c = controller();
    // The pin claims one byte more than the stream delivers — the
    // expected_size expectation rejects before anything publishes.
    let mut pin = provider.pin_for();
    pin.expected_size = pin.expected_size.map(|n| n + 1);
    let it = ImportIntent {
        import_id: ImportId::new(111),
        expected_project_revision: ProjectRevision(0),
        source: pin,
        target: None,
    };
    let err = import_verified(
        &provider,
        &it,
        &store(&tree),
        &blobs(&tree),
        &StagedBlobPublisher,
        &mut c,
        &cx(),
    )
    .unwrap_err();
    assert!(
        matches!(err, ImportError::IntegrityMismatch { .. }),
        "unexpected: {err:?}"
    );
    // Nothing committed, nothing published, no reuse.
    assert_eq!(c.live().applied_imports.len(), 0);
    assert_eq!(c.live().assets.len(), 0);
    assert_eq!(c.live().sources.len(), 0);
    let digest = sha256_of(b"size-mismatch-bytes");
    assert!(!store(&tree).blob_path(&digest).exists());
    // The job parks at Started — resumable state, never committed.
    let jobs = inspect_imports(&store(&tree), c.live()).unwrap();
    assert_eq!(jobs[0].stage, ImportStage::Started);
    assert!(!jobs[0].applied);

    // An honest pin under a fresh ImportId still converges — the
    // rejection left no poisoned state behind.
    let it_ok = ImportIntent {
        import_id: ImportId::new(112),
        expected_project_revision: ProjectRevision(0),
        source: provider.pin_for(),
        target: None,
    };
    let out = import_verified(
        &provider,
        &it_ok,
        &store(&tree),
        &blobs(&tree),
        &StagedBlobPublisher,
        &mut c,
        &cx(),
    )
    .expect("honest import after size rejection");
    assert_eq!(out.byte_len, b"size-mismatch-bytes".len() as u64);
    assert_eq!(c.live().applied_imports.len(), 1);
}

#[test]
fn staged_drift_is_corrupt() {
    let tree = TempTree::new("imp-drift");
    let bytes: Vec<u8> = (0..8_192u32)
        .map(|i| u8::try_from(i % 251).unwrap())
        .collect();
    let eof_cancelling = CancelOnEofProvider {
        inner: ScriptedProvider {
            id: pid(3),
            bytes: bytes.clone(),
            chunk: 1024,
            digest_override: None,
        },
    };
    let healthy = ScriptedProvider {
        id: pid(3),
        bytes: bytes.clone(),
        chunk: 1024,
        digest_override: None,
    };
    let mut c = controller();
    let it = ImportIntent {
        import_id: ImportId::new(113),
        expected_project_revision: ProjectRevision(0),
        source: healthy.pin_for(),
        target: None,
    };

    // Park at Staged: the cancel lands at provider EOF after the
    // staged bytes are durable but before verification.
    let err = import_verified(
        &eof_cancelling,
        &it,
        &store(&tree),
        &blobs(&tree),
        &StagedBlobPublisher,
        &mut c,
        &cx(),
    )
    .unwrap_err();
    assert!(
        matches!(&err, ImportError::Provider(e) if e.kind() == ProviderErrorKind::Cancelled),
        "unexpected: {err:?}"
    );
    let jobs = inspect_imports(&store(&tree), c.live()).unwrap();
    assert_eq!(jobs[0].stage, ImportStage::Staged);

    // Drift the staged bytes on disk, then resume: verify_staged
    // re-measures and must reject as Corrupt — drifted bytes are
    // never published.
    let staged = store(&tree).staging_dir(it.import_id).join("source.bin");
    let mut drifted = fs::read(&staged).expect("staged bytes");
    drifted[0] ^= 0xFF;
    fs::write(&staged, &drifted).expect("drift staged bytes");

    let err = import_verified(
        &healthy,
        &it,
        &store(&tree),
        &blobs(&tree),
        &StagedBlobPublisher,
        &mut c,
        &cx(),
    )
    .unwrap_err();
    assert!(
        matches!(err, ImportError::Corrupt { .. }),
        "unexpected: {err:?}"
    );
    assert_eq!(c.live().applied_imports.len(), 0);
    assert_eq!(c.live().assets.len(), 0);
    assert!(!store(&tree).blob_path(&sha256_of(&bytes)).exists());
    // The manifest stays at Staged — the drift is reported, not hidden.
    let jobs = inspect_imports(&store(&tree), c.live()).unwrap();
    assert_eq!(jobs[0].stage, ImportStage::Staged);
    assert!(!jobs[0].applied);

    // Restoring the honest bytes lets the same ImportId converge —
    // Corrupt is a refusal, not a poisoned terminal state.
    fs::write(&staged, &bytes).expect("restore staged bytes");
    let out = import_verified(
        &healthy,
        &it,
        &store(&tree),
        &blobs(&tree),
        &StagedBlobPublisher,
        &mut c,
        &cx(),
    )
    .expect("resumed import after drift repair");
    assert_eq!(out.content_digest, sha256_of(&bytes));
    assert_eq!(c.live().applied_imports.len(), 1);
}

#[test]
fn existing_blob_mismatch_is_integrity_error() {
    let tree = TempTree::new("imp-blobocc");
    let payload = b"content-the-blob-claims-to-be".to_vec();
    let provider = ScriptedProvider {
        id: pid(3),
        bytes: payload.clone(),
        chunk: 4096,
        digest_override: None,
    };
    let mut c = controller();
    let it = ImportIntent {
        import_id: ImportId::new(115),
        expected_project_revision: ProjectRevision(0),
        source: provider.pin_for(),
        target: None,
    };

    // A squatting occupant already sits at the content-addressed
    // path: the name matches the digest, the bytes do not. Publish
    // must verify-and-reject — never overwrite, never reuse.
    let digest = sha256_of(&payload);
    let sha_dir = store(&tree).blob_dir().join("sha256");
    fs::create_dir_all(&sha_dir).unwrap();
    let occupant = sha_dir.join(digest.hex());
    fs::write(&occupant, b"squatter-occupant-bytes").unwrap();

    let err = import_verified(
        &provider,
        &it,
        &store(&tree),
        &blobs(&tree),
        &StagedBlobPublisher,
        &mut c,
        &cx(),
    )
    .unwrap_err();
    assert!(
        matches!(err, ImportError::IntegrityMismatch { .. }),
        "unexpected: {err:?}"
    );
    // The occupant is untouched — rejected, not overwritten.
    assert_eq!(
        fs::read(&occupant).expect("occupant readable"),
        b"squatter-occupant-bytes"
    );
    assert_eq!(c.live().applied_imports.len(), 0);
    assert_eq!(c.live().assets.len(), 0);
    // Publish was never recorded — the job parks at Verified.
    let jobs = inspect_imports(&store(&tree), c.live()).unwrap();
    assert_eq!(jobs[0].stage, ImportStage::Verified);
    assert!(!jobs[0].applied);

    // Only byte-exact content may be reused: repairing the occupant
    // lets the same ImportId converge through the honest Reused path.
    fs::write(&occupant, &payload).expect("repair occupant");
    let out = import_verified(
        &provider,
        &it,
        &store(&tree),
        &blobs(&tree),
        &StagedBlobPublisher,
        &mut c,
        &cx(),
    )
    .expect("reuse after occupant repair");
    assert_eq!(out.blob.materialized, BlobMaterialization::Reused);
    assert_eq!(c.live().applied_imports.len(), 1);
}

#[test]
fn byte_budget_is_enforced_during_staging() {
    let tree = TempTree::new("imp-budget");
    let provider = ScriptedProvider {
        id: pid(3),
        bytes: vec![0xAB; 1 << 20],
        chunk: 4096,
        digest_override: None,
    };
    let mut cx = cx();
    cx.limits.max_bytes = 4096;
    let mut c = controller();
    let it = ImportIntent {
        import_id: ImportId::new(43),
        expected_project_revision: ProjectRevision(0),
        source: provider.pin_for(),
        target: None,
    };
    let err = import_verified(
        &provider,
        &it,
        &store(&tree),
        &blobs(&tree),
        &StagedBlobPublisher,
        &mut c,
        &cx,
    )
    .unwrap_err();
    assert!(
        matches!(&err, ImportError::Provider(e) if e.kind() == ProviderErrorKind::BudgetExceeded)
            || matches!(err, ImportError::IntegrityMismatch { .. }),
        "unexpected: {err:?}"
    );
}

// ── stale revision + explicit rebase ─────────────────────────────

#[test]
fn stale_revision_rejected_then_explicit_rebase_converges() {
    let tree = TempTree::new("imp-stale");
    tree.write("a.bin", b"stale-bytes");
    tree.write("b.bin", b"other-bytes");
    let provider = LocalFolderProvider::new(pid(1), tree.path()).unwrap();
    let mut c = controller();

    // Import A succeeds → live revision advances.
    let a = intent(&provider, 51, "a.bin", 0);
    run(&provider, &a, &tree, &mut c).expect("import a");
    let live = c.live_revision().0;
    assert_eq!(live, 1);

    // Import B captured expected_revision = 0 before A committed —
    // its commit must be rejected as stale, never silently moved.
    let b = intent(&provider, 52, "b.bin", 0);
    let err = run(&provider, &b, &tree, &mut c).unwrap_err();
    assert!(
        matches!(
            err,
            ImportError::StaleRevision {
                expected: 0,
                actual: 1
            }
        ),
        "unexpected: {err:?}"
    );
    // Blob was published and is retained as a protected orphan.
    let jobs = inspect_imports(&store(&tree), c.live()).unwrap();
    let b_job = jobs
        .iter()
        .find(|j| j.import_id == ImportId::new(52))
        .unwrap();
    assert_eq!(b_job.stage, ImportStage::Published);
    assert!(!b_job.applied);

    // Explicit rebase is the only resolution.
    rebase_import(
        &store(&tree),
        ImportId::new(52),
        ProjectRevision(live),
        c.live(),
    )
    .unwrap();
    let out = run(&provider, &b, &tree, &mut c).expect("rebased import");
    assert_eq!(out.commit.revision, c.live_revision());
    assert_eq!(c.live().applied_imports.len(), 2);
}

// ── target validation: missing lane / wrong track ────────────────

fn dummy_target(track: TrackId, lane: synvelis_project::LaneId) -> ImportTarget {
    ImportTarget {
        track_id: track,
        lane_id: lane,
        placement: ClipPlacement {
            anchor: musical_anchor(),
            extent: ClipExtent::Musical(MusicalDuration::new(960).unwrap()),
        },
        playback: ClipPlayback {
            source_region: SourceRange::try_new(
                SourceFrame::new(0).unwrap(),
                SourceFrame::new(960).unwrap(),
            )
            .unwrap(),
            mapping: PlaybackMapping::Natural,
        },
    }
}

fn musical_anchor() -> synvelis_project::TimeAnchor {
    synvelis_project::TimeAnchor::Musical(MusicalTick::new(0))
}

#[test]
fn missing_lane_target_is_rejected_without_clip() {
    let tree = TempTree::new("imp-lane");
    tree.write("a.bin", b"lane-bytes");
    let provider = LocalFolderProvider::new(pid(1), tree.path()).unwrap();
    let mut c = controller();
    let mut it = intent(&provider, 61, "a.bin", 0);
    it.target = Some(dummy_target(
        TrackId::new(1),
        synvelis_project::LaneId::new(999),
    ));

    let err = run(&provider, &it, &tree, &mut c).unwrap_err();
    assert!(
        matches!(err, ImportError::CommitRejected { .. }),
        "unexpected: {err:?}"
    );
    // Nothing registered — no clip anywhere.
    assert_eq!(c.live().applied_imports.len(), 0);
    assert_eq!(c.live().clips.len(), 0);
    assert_eq!(c.live().assets.len(), 0);
}

#[test]
fn wrong_track_lane_target_is_rejected() {
    let tree = TempTree::new("imp-wrongtrack");
    tree.write("a.bin", b"track-bytes");
    let provider = LocalFolderProvider::new(pid(1), tree.path()).unwrap();
    let mut c = controller();

    // Track A + lane; Track B exists but owns nothing.
    c.apply(Command {
        expected_revision: c.live_revision(),
        op: ProjectOp::AddTrack { name: "A".into() },
    })
    .unwrap();
    let track_a = c.live().tracks.keys().next().copied().unwrap();
    c.apply(Command {
        expected_revision: c.live_revision(),
        op: ProjectOp::AddLane { track_id: track_a },
    })
    .unwrap();
    let lane = c.live().lanes.keys().next().copied().unwrap();
    c.apply(Command {
        expected_revision: c.live_revision(),
        op: ProjectOp::AddTrack { name: "B".into() },
    })
    .unwrap();
    let track_b = c
        .live()
        .tracks
        .keys()
        .find(|t| **t != track_a)
        .copied()
        .unwrap();

    let mut it = intent(&provider, 63, "a.bin", c.live_revision().0);
    it.target = Some(dummy_target(track_b, lane));
    let err = run(&provider, &it, &tree, &mut c).unwrap_err();
    assert!(
        matches!(err, ImportError::CommitRejected { .. }),
        "unexpected: {err:?}"
    );
    assert_eq!(c.live().clips.len(), 0);
    assert_eq!(c.live().applied_imports.len(), 0);
}

// ── publish fault trichotomy ─────────────────────────────────────

/// Scripted publisher: replays a queue of results, then delegates to
/// the real `StagedBlobPublisher`.
struct ScriptedPublisher {
    results: Mutex<Vec<Result<(), BlobPublishError>>>,
    calls: AtomicUsize,
}

impl ScriptedPublisher {
    fn new(results: Vec<BlobPublishError>) -> Self {
        Self {
            results: Mutex::new(results.into_iter().map(Err).collect()),
            calls: AtomicUsize::new(0),
        }
    }
}

fn publish_failure(
    kind: PublishFailureKind,
    phase: PublishPhase,
    effect: PublishEffect,
) -> BlobPublishError {
    BlobPublishError::Publish(BlobPublishFailure {
        kind,
        phase,
        effect,
        durability: DurabilityEvidence::None,
        directory_sync: DirectorySync::Unknown,
        detail: "scripted fault".into(),
    })
}

impl BlobPublisher for ScriptedPublisher {
    fn publish(
        &self,
        staged_source: &std::path::Path,
        expected: &ContentDigest,
        expected_len: u64,
        destination: &std::path::Path,
        durability: synvelis_library::PublishDurability,
        cx: &ProviderContext,
    ) -> Result<synvelis_library::BlobPublishReceipt, BlobPublishError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let scripted = self.results.lock().unwrap().pop();
        match scripted {
            Some(Err(e)) => Err(e),
            _ => StagedBlobPublisher.publish(
                staged_source,
                expected,
                expected_len,
                destination,
                durability,
                cx,
            ),
        }
    }
}

#[test]
fn publish_failure_resumes_from_manifest() {
    let tree = TempTree::new("imp-pubfail");
    let mut bytes = Vec::new();
    for i in 0..50_000u32 {
        bytes.push(u8::try_from(i % 251).unwrap());
    }
    let provider = ScriptedProvider {
        id: pid(3),
        bytes,
        chunk: 8192,
        digest_override: None,
    };
    let publisher = ScriptedPublisher::new(vec![publish_failure(
        PublishFailureKind::Io,
        PublishPhase::Publish,
        PublishEffect::NotPublished,
    )]);
    let mut c = controller();
    let it = ImportIntent {
        import_id: ImportId::new(71),
        expected_project_revision: ProjectRevision(0),
        source: provider.pin_for(),
        target: None,
    };
    let err = import_verified(
        &provider,
        &it,
        &store(&tree),
        &blobs(&tree),
        &publisher,
        &mut c,
        &cx(),
    )
    .unwrap_err();
    assert!(matches!(err, ImportError::PublishFailed { .. }), "{err:?}");
    // Manifest parked at Verified — nothing committed, nothing lost.
    let jobs = inspect_imports(&store(&tree), c.live()).unwrap();
    assert_eq!(jobs[0].stage, ImportStage::Verified);
    assert_eq!(c.live().applied_imports.len(), 0);

    // Retry with the publisher recovered: resumes at Verified, does
    // not re-stage (the staged file is still authoritative).
    let publisher2 = ScriptedPublisher::new(vec![]);
    let out = import_verified(
        &provider,
        &it,
        &store(&tree),
        &blobs(&tree),
        &publisher2,
        &mut c,
        &cx(),
    )
    .expect("resumed import");
    assert_eq!(out.commit.revision, c.live_revision());
    assert_eq!(c.live().applied_imports.len(), 1);
}

#[test]
fn indeterminate_publish_is_reconciled_not_misreported() {
    let tree = TempTree::new("imp-indet");
    let provider = ScriptedProvider {
        id: pid(3),
        bytes: b"indeterminate-bytes".to_vec(),
        chunk: 4096,
        digest_override: None,
    };
    // Two indeterminate outcomes: reconcile finds nothing, retries,
    // still indeterminate → PublishIndeterminate, never "not
    // published".
    let publisher = ScriptedPublisher::new(vec![
        publish_failure(
            PublishFailureKind::Io,
            PublishPhase::Publish,
            PublishEffect::Indeterminate,
        ),
        publish_failure(
            PublishFailureKind::Io,
            PublishPhase::Publish,
            PublishEffect::Indeterminate,
        ),
    ]);
    let mut c = controller();
    let it = ImportIntent {
        import_id: ImportId::new(73),
        expected_project_revision: ProjectRevision(0),
        source: provider.pin_for(),
        target: None,
    };
    let err = import_verified(
        &provider,
        &it,
        &store(&tree),
        &blobs(&tree),
        &publisher,
        &mut c,
        &cx(),
    )
    .unwrap_err();
    assert!(
        matches!(err, ImportError::PublishIndeterminate { .. }),
        "unexpected: {err:?}"
    );
    // The indeterminacy is persisted on the manifest for review.
    let jobs = inspect_imports(&store(&tree), c.live()).unwrap();
    assert!(jobs[0].publish_indeterminate);
    assert_eq!(c.live().applied_imports.len(), 0);
}

struct DirSyncFailPublisher;
impl BlobPublisher for DirSyncFailPublisher {
    fn publish(
        &self,
        staged_source: &std::path::Path,
        expected: &ContentDigest,
        expected_len: u64,
        destination: &std::path::Path,
        durability: synvelis_library::PublishDurability,
        cx: &ProviderContext,
    ) -> Result<synvelis_library::BlobPublishReceipt, BlobPublishError> {
        StagedBlobPublisher.publish(
            staged_source,
            expected,
            expected_len,
            destination,
            durability,
            cx,
        )?;
        Err(BlobPublishError::Publish(BlobPublishFailure {
            kind: PublishFailureKind::Io,
            phase: PublishPhase::DirectorySync,
            effect: PublishEffect::Published,
            durability: DurabilityEvidence::FileAndDirectorySynced,
            directory_sync: DirectorySync::Failed,
            detail: "scripted dirsync failure".into(),
        }))
    }
}

#[test]
fn directory_sync_failure_is_recorded_not_hidden() {
    let tree = TempTree::new("imp-dirsync");
    let provider = ScriptedProvider {
        id: pid(3),
        bytes: b"dirsync-bytes".to_vec(),
        chunk: 4096,
        digest_override: None,
    };
    // Publish lands (effect Published) but directory sync fails —
    // import proceeds and records DirectorySync::Failed honestly.
    let publisher = ScriptedPublisher::new(vec![publish_failure(
        PublishFailureKind::Io,
        PublishPhase::DirectorySync,
        PublishEffect::Published,
    )]);
    // The scripted failure has effect Published but the double does
    // not actually place the blob — the reconcile verify would fail.
    // Use a publisher that fails AFTER a real publish instead:
    // delegate-then-fail is not expressible, so emulate by having the
    // first call really publish then report the dirsync failure.
    let _ = publisher;
    let mut c = controller();
    let it = ImportIntent {
        import_id: ImportId::new(75),
        expected_project_revision: ProjectRevision(0),
        source: provider.pin_for(),
        target: None,
    };
    let out = import_verified(
        &provider,
        &it,
        &store(&tree),
        &blobs(&tree),
        &DirSyncFailPublisher,
        &mut c,
        &cx(),
    )
    .expect("import with dirsync failure recorded");
    assert_eq!(out.blob.directory_sync, DirectorySync::Failed);
    assert_eq!(c.live().applied_imports.len(), 1);
}

/// Delegates to the real publisher, then rewrites the receipt's
/// `directory_sync` to `Unsupported` — models a platform whose
/// publish completed but cannot prove directory sync. Like every
/// scripted double this proves *classification* only, never real
/// durability.
struct DirSyncUnsupportedPublisher;

impl BlobPublisher for DirSyncUnsupportedPublisher {
    fn publish(
        &self,
        staged_source: &std::path::Path,
        expected: &ContentDigest,
        expected_len: u64,
        destination: &std::path::Path,
        durability: synvelis_library::PublishDurability,
        cx: &ProviderContext,
    ) -> Result<synvelis_library::BlobPublishReceipt, BlobPublishError> {
        let mut receipt = StagedBlobPublisher.publish(
            staged_source,
            expected,
            expected_len,
            destination,
            durability,
            cx,
        )?;
        receipt.directory_sync = DirectorySync::Unsupported;
        Ok(receipt)
    }
}

#[test]
fn directory_sync_unsupported_is_recorded_not_hidden() {
    let tree = TempTree::new("imp-dirsync-unsup");
    let provider = ScriptedProvider {
        id: pid(3),
        bytes: b"dirsync-unsupported-bytes".to_vec(),
        chunk: 4096,
        digest_override: None,
    };
    // Publish lands for real; only the directory-sync verdict is
    // scripted — it must be recorded on receipt + manifest and must
    // not be conflated with publish success.
    let mut c = controller();
    let it = ImportIntent {
        import_id: ImportId::new(117),
        expected_project_revision: ProjectRevision(0),
        source: provider.pin_for(),
        target: None,
    };
    let out = import_verified(
        &provider,
        &it,
        &store(&tree),
        &blobs(&tree),
        &DirSyncUnsupportedPublisher,
        &mut c,
        &cx(),
    )
    .expect("import with dirsync unsupported recorded");
    assert_eq!(out.blob.directory_sync, DirectorySync::Unsupported);
    assert_eq!(out.blob.materialized, BlobMaterialization::Created);
    // The manifest persists the same honest verdict.
    let manifest: ImportManifest = serde_json::from_slice(
        &fs::read(
            store(&tree)
                .staging_dir(it.import_id)
                .join("import-manifest.json"),
        )
        .expect("manifest readable"),
    )
    .expect("manifest parses");
    assert_eq!(manifest.stage, ImportStage::Committed);
    assert_eq!(manifest.directory_sync, Some(DirectorySync::Unsupported));
    // Publish/commit converged independently of the dirsync verdict.
    assert_eq!(out.commit.revision, c.live_revision());
    assert_eq!(c.live().applied_imports.len(), 1);
    assert_eq!(c.live().assets.len(), 1);
}

// ── legacy rootless GC refusal ─────────────────────────────────

fn assert_rootless_gc_refused(store: &ImportStore, project: &Project) {
    let error = gc_orphans(store, project).expect_err("rootless GC must refuse before any sweep");
    assert!(
        matches!(
            &error,
            ImportError::JobState { detail }
                if detail
                    == "orphan GC refused: complete roots and a current exclusive writer lease are required"
        ),
        "{error}"
    );
}

#[test]
fn rootless_gc_refuses_without_touching_blobs_or_applied_staging() {
    let tree = TempTree::new("imp-rootless-gc");
    let payload = b"gc-bytes";
    tree.write("a.bin", payload);
    let provider = LocalFolderProvider::new(pid(1), tree.path()).unwrap();
    let mut c = controller();
    let it = intent(&provider, 81, "a.bin", 0);
    let out = run(&provider, &it, &tree, &mut c).expect("import");
    let store = store(&tree);
    let manifest = store.staging_dir(it.import_id).join("import-manifest.json");
    let manifest_bytes = fs::read(&manifest).unwrap();
    let sha_dir = store.blob_dir().join("sha256");
    let orphan = store.blob_path(&sha256_of(b"orphan"));
    let foreign = sha_dir.join("not-a-digest.txt");
    let legacy = store.blob_dir().join("legacyflat");
    fs::write(&orphan, b"orphan").unwrap();
    fs::write(&foreign, b"foreign").unwrap();
    fs::write(&legacy, b"legacy").unwrap();

    // Even apparently unreferenced, correctly named media, and an applied
    // Committed manifest do not make this incomplete call safe to mutate.
    assert_rootless_gc_refused(&store, c.live());
    let jobs = inspect_imports(&store, c.live()).unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].import_id, it.import_id);
    assert_eq!(jobs[0].stage, ImportStage::Committed);
    assert!(jobs[0].applied);
    assert_eq!(fs::read(&manifest).unwrap(), manifest_bytes);
    assert_eq!(
        fs::read(store.blob_path(&out.content_digest))
            .unwrap()
            .as_slice(),
        payload
    );
    assert_eq!(fs::read(&orphan).unwrap().as_slice(), b"orphan");
    assert_eq!(fs::read(&foreign).unwrap().as_slice(), b"foreign");
    assert_eq!(fs::read(&legacy).unwrap().as_slice(), b"legacy");
}

#[test]
fn rootless_gc_refuses_before_reading_unavailable_or_creating_missing_roots() {
    let tree = TempTree::new("imp-rootless-missing");
    let staging = tree.write("staging-file", b"not a staging directory");
    let media = tree.join("absent-media");
    let store = ImportStore::new(staging.clone(), media.clone());
    let c = controller();
    assert_rootless_gc_refused(&store, c.live());
    assert_eq!(
        fs::read(staging).unwrap().as_slice(),
        b"not a staging directory"
    );
    assert!(!media.exists());
}

#[test]
fn rootless_gc_refuses_without_touching_published_uncommitted_import() {
    let tree = TempTree::new("imp-gcprotect");
    let provider = ScriptedProvider {
        id: pid(3),
        bytes: b"protected-bytes".to_vec(),
        chunk: 4096,
        digest_override: None,
    };
    // Publish succeeds; commit fails via a foreign manifest? Simpler:
    // use a stale-revision failure after publish.
    let publisher = ScriptedPublisher::new(vec![]);
    let mut c = controller();
    // Bump revision first so the import's expected rev is stale.
    c.apply(Command {
        expected_revision: c.live_revision(),
        op: ProjectOp::SetProjectName { name: "x".into() },
    })
    .unwrap();
    let it = ImportIntent {
        import_id: ImportId::new(83),
        expected_project_revision: ProjectRevision(0),
        source: provider.pin_for(),
        target: None,
    };
    let err = import_verified(
        &provider,
        &it,
        &store(&tree),
        &blobs(&tree),
        &publisher,
        &mut c,
        &cx(),
    )
    .unwrap_err();
    assert!(matches!(err, ImportError::StaleRevision { .. }));

    let store = store(&tree);
    let digest = sha256_of(b"protected-bytes");
    let manifest = store.staging_dir(it.import_id).join("import-manifest.json");
    let manifest_bytes = fs::read(&manifest).unwrap();
    assert_rootless_gc_refused(&store, c.live());
    let jobs = inspect_imports(&store, c.live()).unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].import_id, it.import_id);
    assert_eq!(jobs[0].stage, ImportStage::Published);
    assert_eq!(jobs[0].content_digest.as_ref(), Some(&digest));
    assert!(!jobs[0].applied);
    assert_eq!(fs::read(manifest).unwrap(), manifest_bytes);
    assert_eq!(
        fs::read(store.blob_path(&digest)).unwrap().as_slice(),
        b"protected-bytes"
    );
}

// ── namespace separation ─────────────────────────────────────────

#[test]
fn sha256_namespace_cannot_collide_with_legacy_flat() {
    let tree = TempTree::new("imp-ns");
    let blob_root = store(&tree).blob_dir();
    fs::create_dir_all(&blob_root).unwrap();
    // Legacy flat blob: filename-safe identity, no colon — still
    // resolves to <root>/<name> exactly as before.
    fs::write(blob_root.join("abcd1234"), b"legacy").unwrap();
    let legacy = LocalBlobDir::new(&blob_root);
    let obj = legacy
        .open(&ObjectIdentity::new("abcd1234").unwrap())
        .expect("legacy flat blob");
    assert_eq!(obj.byte_len, 6);

    // A sha256-namespaced identity resolves into sha256/<hex> — a
    // different directory, so no flat name can shadow it.
    let digest = sha256_of(b"namespaced");
    let sha_dir = blob_root.join("sha256");
    fs::create_dir_all(&sha_dir).unwrap();
    fs::write(sha_dir.join(digest.hex()), b"namespaced").unwrap();
    let obj = legacy
        .open(&ObjectIdentity::new(digest.to_string()).unwrap())
        .unwrap();
    assert_eq!(obj.byte_len, 10);
    // The flat file of the same hex text does NOT satisfy the
    // namespaced identity (different path).
    fs::write(blob_root.join(digest.hex()), b"shadow").unwrap();
    let obj = legacy
        .open(&ObjectIdentity::new(digest.to_string()).unwrap())
        .unwrap();
    let mut got = Vec::new();
    obj.reader.take(64).read_to_end(&mut got).unwrap();
    assert_eq!(got, b"namespaced");
}

// ── ALIB-07 fault matrix: cancel / cross-provider share ─────────

/// Fires `on_read` once, just before the first `read` returns —
/// deterministic mid-stream abort injection.
struct ArmOnRead {
    inner: Box<dyn Read + Send>,
    on_read: Box<dyn Fn() + Send>,
    armed: bool,
}

impl Read for ArmOnRead {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if !self.armed {
            self.armed = true;
            (self.on_read)();
        }
        self.inner.read(buf)
    }
}

/// A [`ScriptedProvider`] whose body stream cancels the caller's
/// context token on the first read — models a user cancel or
/// watchdog abort landing mid-stream.
struct CancelOnReadProvider {
    inner: ScriptedProvider,
}

impl AssetProvider for CancelOnReadProvider {
    fn id(&self) -> ProviderId {
        self.inner.id()
    }
    fn kind(&self) -> ProviderKind {
        self.inner.kind()
    }
    fn capabilities(&self, asset: Option<&RemoteAssetRef>) -> ProviderCapabilities {
        self.inner.capabilities(asset)
    }
    fn browse(
        &self,
        req: &synvelis_library::BrowseRequest,
        cx: &ProviderContext,
    ) -> Result<synvelis_library::BrowsePage, ProviderError> {
        self.inner.browse(req, cx)
    }
    fn stat(
        &self,
        asset: &RemoteAssetRef,
        cx: &ProviderContext,
    ) -> Result<synvelis_library::AssetStat, ProviderError> {
        self.inner.stat(asset, cx)
    }
    fn pin(
        &self,
        asset: &RemoteAssetRef,
        cx: &ProviderContext,
    ) -> Result<PinnedAssetRef, ProviderError> {
        self.inner.pin(asset, cx)
    }
    fn open_pinned(
        &self,
        pin: &PinnedAssetRef,
        cx: &ProviderContext,
    ) -> Result<PinnedRead, ProviderError> {
        let mut pr = self.inner.open_pinned(pin, cx)?;
        let token = cx.cancel.clone();
        pr.reader = Box::new(ArmOnRead {
            inner: pr.reader,
            on_read: Box::new(move || token.cancel()),
            armed: false,
        });
        Ok(pr)
    }
}

#[test]
fn cancel_mid_stream_is_typed_and_same_import_resumes() {
    let tree = TempTree::new("imp-cancel");
    let bytes: Vec<u8> = (0..8_192u32)
        .map(|i| u8::try_from(i % 251).unwrap())
        .collect();
    let cancelling = CancelOnReadProvider {
        inner: ScriptedProvider {
            id: pid(3),
            bytes: bytes.clone(),
            chunk: 1024,
            digest_override: None,
        },
    };
    let healthy = ScriptedProvider {
        id: pid(3),
        bytes,
        chunk: 1024,
        digest_override: None,
    };
    let mut c = controller();
    let pin = healthy.pin_for();
    let it = ImportIntent {
        import_id: ImportId::new(91),
        expected_project_revision: ProjectRevision(0),
        source: pin,
        target: None,
    };

    // First run: the cancel lands after the first body chunk → typed
    // Cancelled, nothing committed, no asset/source registered.
    let err = import_verified(
        &cancelling,
        &it,
        &store(&tree),
        &blobs(&tree),
        &StagedBlobPublisher,
        &mut c,
        &cx(),
    )
    .unwrap_err();
    assert!(
        matches!(&err, ImportError::Provider(e) if e.kind() == ProviderErrorKind::Cancelled),
        "unexpected: {err:?}"
    );
    assert_eq!(c.live().applied_imports.len(), 0);
    assert_eq!(c.live().assets.len(), 0);

    // Retry under the same ImportId with a live context: the manifest
    // stayed at Started, re-stages, and converges — no duplicates.
    let out = import_verified(
        &healthy,
        &it,
        &store(&tree),
        &blobs(&tree),
        &StagedBlobPublisher,
        &mut c,
        &cx(),
    )
    .expect("resumed import");
    assert_eq!(out.commit.revision, c.live_revision());
    assert_eq!(c.live().applied_imports.len(), 1);
    assert_eq!(c.live().assets.len(), 1);
    assert_eq!(out.source_state, SourceState::Imported);
}

#[test]
fn same_bytes_across_providers_share_one_verified_blob() {
    let tree = TempTree::new("imp-xprov");
    let bytes = b"shared-content-across-providers".to_vec();
    let provider_a = ScriptedProvider {
        id: pid(3),
        bytes: bytes.clone(),
        chunk: 4096,
        digest_override: None,
    };
    let provider_b = ScriptedProvider {
        id: pid(4),
        bytes,
        chunk: 4096,
        digest_override: None,
    };
    let mut c = controller();

    let it_a = ImportIntent {
        import_id: ImportId::new(93),
        expected_project_revision: ProjectRevision(0),
        source: provider_a.pin_for(),
        target: None,
    };
    let out_a = import_verified(
        &provider_a,
        &it_a,
        &store(&tree),
        &blobs(&tree),
        &StagedBlobPublisher,
        &mut c,
        &cx(),
    )
    .expect("import a");
    assert_eq!(out_a.blob.materialized, BlobMaterialization::Created);

    // A different provider serving byte-identical content reuses the
    // published blob — the sha256 namespace is content-addressed,
    // never provider-scoped.
    let it_b = ImportIntent {
        import_id: ImportId::new(94),
        expected_project_revision: c.live_revision(),
        source: provider_b.pin_for(),
        target: None,
    };
    let out_b = import_verified(
        &provider_b,
        &it_b,
        &store(&tree),
        &blobs(&tree),
        &StagedBlobPublisher,
        &mut c,
        &cx(),
    )
    .expect("import b");
    assert_eq!(out_b.blob.materialized, BlobMaterialization::Reused);
    assert_eq!(out_b.content_digest, out_a.content_digest);
    assert_eq!(out_b.blob.identity, out_a.blob.identity);
    assert_ne!(out_b.commit.asset_id, out_a.commit.asset_id);
    assert_ne!(out_b.commit.source_id, out_a.commit.source_id);
    assert_eq!(c.live().applied_imports.len(), 2);
}

// ── LIB-IMPORT-04: phase-boundary cancel（ALIB-07 slice 2）────────

/// Fires the caller's cancel token when the wrapped reader first
/// reports EOF — the cancel lands after staging has persisted
/// `Staged` but before verification re-measures the staged bytes.
struct CancelAtEof {
    inner: Box<dyn Read + Send>,
    token: CancellationToken,
    fired: bool,
}

impl Read for CancelAtEof {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n == 0 && !self.fired {
            self.fired = true;
            self.token.cancel();
        }
        Ok(n)
    }
}

/// A [`ScriptedProvider`] whose body stream cancels the caller's
/// context token at EOF — models a cancel landing in the gap between
/// the staging and verification phases.
struct CancelOnEofProvider {
    inner: ScriptedProvider,
}

impl AssetProvider for CancelOnEofProvider {
    fn id(&self) -> ProviderId {
        self.inner.id()
    }
    fn kind(&self) -> ProviderKind {
        self.inner.kind()
    }
    fn capabilities(&self, asset: Option<&RemoteAssetRef>) -> ProviderCapabilities {
        self.inner.capabilities(asset)
    }
    fn browse(
        &self,
        req: &synvelis_library::BrowseRequest,
        cx: &ProviderContext,
    ) -> Result<synvelis_library::BrowsePage, ProviderError> {
        self.inner.browse(req, cx)
    }
    fn stat(
        &self,
        asset: &RemoteAssetRef,
        cx: &ProviderContext,
    ) -> Result<synvelis_library::AssetStat, ProviderError> {
        self.inner.stat(asset, cx)
    }
    fn pin(
        &self,
        asset: &RemoteAssetRef,
        cx: &ProviderContext,
    ) -> Result<PinnedAssetRef, ProviderError> {
        self.inner.pin(asset, cx)
    }
    fn open_pinned(
        &self,
        pin: &PinnedAssetRef,
        cx: &ProviderContext,
    ) -> Result<PinnedRead, ProviderError> {
        let mut pr = self.inner.open_pinned(pin, cx)?;
        pr.reader = Box::new(CancelAtEof {
            inner: pr.reader,
            token: cx.cancel.clone(),
            fired: false,
        });
        Ok(pr)
    }
}

/// Verify 相 cancel: the token flips at provider EOF — staging
/// completes and persists `Staged`, then verification's re-measure
/// observes the cancel as typed `Cancelled` before anything is
/// published.
#[test]
fn cancel_during_verify_is_typed_and_same_import_resumes() {
    let tree = TempTree::new("imp-verifycancel");
    let bytes: Vec<u8> = (0..8_192u32)
        .map(|i| u8::try_from(i % 251).unwrap())
        .collect();
    let eof_cancelling = CancelOnEofProvider {
        inner: ScriptedProvider {
            id: pid(3),
            bytes: bytes.clone(),
            chunk: 1024,
            digest_override: None,
        },
    };
    let healthy = ScriptedProvider {
        id: pid(3),
        bytes,
        chunk: 1024,
        digest_override: None,
    };
    let mut c = controller();
    let it = ImportIntent {
        import_id: ImportId::new(94),
        expected_project_revision: ProjectRevision(0),
        source: healthy.pin_for(),
        target: None,
    };

    let err = import_verified(
        &eof_cancelling,
        &it,
        &store(&tree),
        &blobs(&tree),
        &StagedBlobPublisher,
        &mut c,
        &cx(),
    )
    .unwrap_err();
    assert!(
        matches!(&err, ImportError::Provider(e) if e.kind() == ProviderErrorKind::Cancelled),
        "unexpected: {err:?}"
    );
    // Staging finished and persisted; verification never recorded —
    // nothing published, nothing committed.
    let jobs = inspect_imports(&store(&tree), c.live()).unwrap();
    assert_eq!(jobs[0].stage, ImportStage::Staged);
    assert!(!jobs[0].applied);
    assert_eq!(c.live().applied_imports.len(), 0);
    assert_eq!(c.live().assets.len(), 0);

    // Retry under the same `ImportId` with a live context resumes at
    // verification: the staged bytes are re-measured, published once,
    // and committed once — no duplicate registration.
    let out = import_verified(
        &healthy,
        &it,
        &store(&tree),
        &blobs(&tree),
        &StagedBlobPublisher,
        &mut c,
        &cx(),
    )
    .expect("resumed import");
    assert_eq!(out.commit.revision, c.live_revision());
    assert_eq!(c.live().applied_imports.len(), 1);
    assert_eq!(c.live().assets.len(), 1);
    assert_eq!(c.live().sources.len(), 1);
}

/// Publish 相 cancel: the publisher reports the typed `Interrupted`
/// terminal — the manifest must stay `Verified` (publish was never
/// recorded) and the same `ImportId` must resume cleanly.
#[test]
fn cancel_during_publish_is_typed_and_same_import_resumes() {
    let tree = TempTree::new("imp-pubcancel");
    let provider = ScriptedProvider {
        id: pid(3),
        bytes: b"publish-cancel-bytes".to_vec(),
        chunk: 4096,
        digest_override: None,
    };
    // One scripted interrupt, then the publisher delegates to the
    // real staged pipeline — models a cancel observed inside the
    // publish copy as a typed terminal, not a crash.
    let publisher = ScriptedPublisher::new(vec![BlobPublishError::Interrupted(
        ProviderError::new(ProviderErrorKind::Cancelled, "scripted publish cancel"),
    )]);
    let mut c = controller();
    let it = ImportIntent {
        import_id: ImportId::new(95),
        expected_project_revision: ProjectRevision(0),
        source: provider.pin_for(),
        target: None,
    };
    let err = import_verified(
        &provider,
        &it,
        &store(&tree),
        &blobs(&tree),
        &publisher,
        &mut c,
        &cx(),
    )
    .unwrap_err();
    assert!(
        matches!(&err, ImportError::Provider(e) if e.kind() == ProviderErrorKind::Cancelled),
        "unexpected: {err:?}"
    );
    // Publish was never recorded: manifest stays Verified, nothing
    // committed, no asset/source registered.
    let jobs = inspect_imports(&store(&tree), c.live()).unwrap();
    assert_eq!(jobs[0].stage, ImportStage::Verified);
    assert_eq!(c.live().applied_imports.len(), 0);
    assert_eq!(c.live().assets.len(), 0);

    // Retry under the same ImportId and context: the scripted fault
    // is consumed, the real publish runs, and the import commits —
    // no duplicate registration.
    let out = import_verified(
        &provider,
        &it,
        &store(&tree),
        &blobs(&tree),
        &publisher,
        &mut c,
        &cx(),
    )
    .expect("resumed import");
    assert_eq!(out.commit.revision, c.live_revision());
    assert_eq!(c.live().applied_imports.len(), 1);
    assert_eq!(c.live().assets.len(), 1);
    assert_eq!(publisher.calls.load(Ordering::SeqCst), 2);
}

/// Delegates to the real publisher, then raises the caller's cancel
/// token before returning the receipt — models a cancel landing in
/// the publish tail (post-copy seal/publish/dirsync) that the
/// publisher's own per-chunk checks cannot observe.
struct CancelAfterPublish;

impl BlobPublisher for CancelAfterPublish {
    fn publish(
        &self,
        staged_source: &std::path::Path,
        expected: &ContentDigest,
        expected_len: u64,
        destination: &std::path::Path,
        durability: synvelis_library::PublishDurability,
        cx: &ProviderContext,
    ) -> Result<synvelis_library::BlobPublishReceipt, BlobPublishError> {
        let receipt = StagedBlobPublisher.publish(
            staged_source,
            expected,
            expected_len,
            destination,
            durability,
            cx,
        )?;
        cx.cancel.cancel();
        Ok(receipt)
    }
}

/// Commit 相 cancel: the pre-commit checkpoint must observe a cancel
/// that landed after the publish tail, park the job at `Published`
/// with the verified blob retained, and let a retry commit without
/// re-publishing.
#[test]
fn cancel_at_commit_boundary_parks_at_published_and_resumes() {
    let tree = TempTree::new("imp-commitcancel");
    let provider = ScriptedProvider {
        id: pid(3),
        bytes: b"commit-boundary-cancel".to_vec(),
        chunk: 4096,
        digest_override: None,
    };
    let mut c = controller();
    let it = ImportIntent {
        import_id: ImportId::new(97),
        expected_project_revision: ProjectRevision(0),
        source: provider.pin_for(),
        target: None,
    };
    // The blob publishes for real; the cancel lands after the
    // publisher's last checkpoint — only the pre-commit checkpoint
    // can still observe it.
    let err = import_verified(
        &provider,
        &it,
        &store(&tree),
        &blobs(&tree),
        &CancelAfterPublish,
        &mut c,
        &cx(),
    )
    .unwrap_err();
    assert!(
        matches!(&err, ImportError::Provider(e) if e.kind() == ProviderErrorKind::Cancelled),
        "unexpected: {err:?}"
    );
    let jobs = inspect_imports(&store(&tree), c.live()).unwrap();
    assert_eq!(jobs[0].stage, ImportStage::Published);
    assert!(!jobs[0].applied);
    assert_eq!(c.live().applied_imports.len(), 0);
    // The verified blob is on disk and manifest-protected.
    let digest = sha256_of(b"commit-boundary-cancel");
    assert!(store(&tree).blob_path(&digest).exists());

    // Resume with a fresh context and a counting publisher: the
    // Published stage skips publish entirely and commits.
    let publisher = ScriptedPublisher::new(vec![]);
    let out = import_verified(
        &provider,
        &it,
        &store(&tree),
        &blobs(&tree),
        &publisher,
        &mut c,
        &cx(),
    )
    .expect("resumed import");
    assert_eq!(out.commit.revision, c.live_revision());
    assert_eq!(out.blob.materialized, BlobMaterialization::Created);
    assert_eq!(publisher.calls.load(Ordering::SeqCst), 0);
    assert_eq!(c.live().applied_imports.len(), 1);
    assert_eq!(c.live().assets.len(), 1);
}

// ── synvelis#1001: concurrent-import residual races ─────────────
//
// The ALIB-05-MW1 lane observed two residual races (issue #1001):
// `reservation_floor` counted sibling staging dirs/manifests so a
// smaller caller-chosen `import_id` lost its job state, and
// same-digest concurrent imports hit the `CreateNew` stat→publish
// TOCTOU into `recoverable{publish-failed}`. The fixes live in the
// library — these tests pin the convergent contract with real
// threads, never serialized submits or distinct-bytes workarounds.

/// Reader parked on its first body read until `open` flips — holds
/// an import at `Started` with its manifest already durable, the
/// transient state a concurrent submit's floor scan observes.
struct ParkedReader {
    inner: Box<dyn Read + Send>,
    open: Arc<AtomicBool>,
    waited: bool,
}

impl Read for ParkedReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if !self.waited {
            self.waited = true;
            let deadline = Instant::now() + Duration::from_secs(10);
            while !self.open.load(Ordering::SeqCst) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        self.inner.read(buf)
    }
}

/// [`ScriptedProvider`] whose body stream parks on first read.
struct ParkedProvider {
    inner: ScriptedProvider,
    open: Arc<AtomicBool>,
}

impl AssetProvider for ParkedProvider {
    fn id(&self) -> ProviderId {
        self.inner.id()
    }
    fn kind(&self) -> ProviderKind {
        self.inner.kind()
    }
    fn capabilities(&self, asset: Option<&RemoteAssetRef>) -> ProviderCapabilities {
        self.inner.capabilities(asset)
    }
    fn browse(
        &self,
        req: &synvelis_library::BrowseRequest,
        cx: &ProviderContext,
    ) -> Result<synvelis_library::BrowsePage, ProviderError> {
        self.inner.browse(req, cx)
    }
    fn stat(
        &self,
        asset: &RemoteAssetRef,
        cx: &ProviderContext,
    ) -> Result<synvelis_library::AssetStat, ProviderError> {
        self.inner.stat(asset, cx)
    }
    fn pin(
        &self,
        asset: &RemoteAssetRef,
        cx: &ProviderContext,
    ) -> Result<PinnedAssetRef, ProviderError> {
        self.inner.pin(asset, cx)
    }
    fn open_pinned(
        &self,
        pin: &PinnedAssetRef,
        cx: &ProviderContext,
    ) -> Result<PinnedRead, ProviderError> {
        let mut pr = self.inner.open_pinned(pin, cx)?;
        pr.reader = Box::new(ParkedReader {
            inner: pr.reader,
            open: self.open.clone(),
            waited: false,
        });
        Ok(pr)
    }
}

/// A sibling job's durable reservation must not gate a smaller
/// caller-chosen `import_id`: the floor constrains generator draws
/// only — the idempotency key's uniqueness is owned by the staging
/// dir + manifest + `applied_imports` registry (synvelis#1001).
#[test]
fn small_import_id_is_not_gated_by_sibling_reservation_floor() {
    let tree = TempTree::new("imp-floorid");
    let sibling_provider = ScriptedProvider {
        id: pid(30),
        bytes: b"sibling-reservation".to_vec(),
        chunk: 4096,
        digest_override: None,
    };
    let small_provider = ScriptedProvider {
        id: pid(31),
        bytes: b"small-import-id".to_vec(),
        chunk: 4096,
        digest_override: None,
    };
    let mut c = ProjectController::new(
        Project::new(ProjectId::new(1), "p"),
        Box::new(CounterIdGenerator::new(1_000_000)),
    );
    // The sibling commits with a hash-scale caller-chosen id — its
    // manifest keeps recording that reservation until GC.
    let sibling = ImportIntent {
        import_id: ImportId::new(1u128 << 62),
        expected_project_revision: ProjectRevision(0),
        source: sibling_provider.pin_for(),
        target: None,
    };
    let sib_out = import_verified(
        &sibling_provider,
        &sibling,
        &store(&tree),
        &blobs(&tree),
        &StagedBlobPublisher,
        &mut c,
        &cx(),
    )
    .expect("sibling import");

    // Pre-fix this returned `JobState` — 7 <= floor. The import must
    // keep its job state; its entity ids still draw above the floor.
    let small = ImportIntent {
        import_id: ImportId::new(7),
        expected_project_revision: c.live_revision(),
        source: small_provider.pin_for(),
        target: None,
    };
    let out = import_verified(
        &small_provider,
        &small,
        &store(&tree),
        &blobs(&tree),
        &StagedBlobPublisher,
        &mut c,
        &cx(),
    )
    .expect("small import id");
    assert_eq!(out.import_id, small.import_id);
    assert_eq!(out.source_state, SourceState::Imported);
    assert_ne!(out.commit.asset_id, sib_out.commit.asset_id);
    assert_ne!(out.commit.source_id, sib_out.commit.source_id);
    assert_eq!(c.live().applied_imports.len(), 2);
}

/// Concurrent submits with small caller-chosen `import_id`s must all
/// keep their job state while a sibling import is parked mid-flight
/// — its durable manifest raises the entity floor but never gates
/// the idempotency key (synvelis#1001).
#[test]
fn concurrent_small_import_ids_survive_in_flight_sibling() {
    const SMALL_JOBS: usize = 3;
    let tree = TempTree::new("imp-floorconc");
    let store = store(&tree);
    let release = Arc::new(AtomicBool::new(false));

    // The sibling parks inside its provider stream at `Started` —
    // its manifest (hash-scale import id + band-drawn entity ids) is
    // already durable while the job itself is still in flight.
    let sibling_provider = ParkedProvider {
        inner: ScriptedProvider {
            id: pid(30),
            bytes: b"sibling-in-flight".to_vec(),
            chunk: 4096,
            digest_override: None,
        },
        open: release.clone(),
    };
    let sibling_pin = sibling_provider.inner.pin_for();
    let sibling_store = store.clone();
    let sibling_blobs = LocalBlobDir::new(store.blob_dir());
    let sibling = std::thread::spawn(move || {
        let mut c = ProjectController::new(
            Project::new(ProjectId::new(1), "sibling"),
            Box::new(CounterIdGenerator::new(1_000_000)),
        );
        let it = ImportIntent {
            import_id: ImportId::new(1u128 << 62),
            expected_project_revision: ProjectRevision(0),
            source: sibling_pin,
            target: None,
        };
        import_verified(
            &sibling_provider,
            &it,
            &sibling_store,
            &sibling_blobs,
            &StagedBlobPublisher,
            &mut c,
            &cx(),
        )
    });

    // Wait for the sibling's manifest — its reservation is durable
    // while the job itself is still parked mid-stream.
    let sibling_manifest = store
        .staging_dir(ImportId::new(1u128 << 62))
        .join("import-manifest.json");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !sibling_manifest.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(sibling_manifest.exists(), "sibling manifest never landed");

    // Three concurrent submits, all with small caller-chosen ids —
    // pre-fix every one failed `JobState` against the sibling's
    // floor; post-fix all keep their job state and commit.
    let smalls: Vec<_> = (0..SMALL_JOBS)
        .map(|i| {
            let provider = ScriptedProvider {
                id: pid(40 + i as u128),
                bytes: vec![u8::try_from(i + 1).unwrap(); 8192],
                chunk: 4096,
                digest_override: None,
            };
            let pin = provider.pin_for();
            let import_id = ImportId::new(11 * (i as u128 + 1));
            let store = store.clone();
            let blobs = LocalBlobDir::new(store.blob_dir());
            std::thread::spawn(move || {
                let mut c = ProjectController::new(
                    Project::new(ProjectId::new(1), "small"),
                    Box::new(CounterIdGenerator::new(2_000_000 + 1_000_000 * i as u128)),
                );
                let it = ImportIntent {
                    import_id,
                    expected_project_revision: ProjectRevision(0),
                    source: pin,
                    target: None,
                };
                import_verified(
                    &provider,
                    &it,
                    &store,
                    &blobs,
                    &StagedBlobPublisher,
                    &mut c,
                    &cx(),
                )
            })
        })
        .collect();
    for (i, handle) in smalls.into_iter().enumerate() {
        handle
            .join()
            .expect("small join")
            .unwrap_or_else(|e| panic!("small import {i} lost its job state: {e:?}"));
    }
    release.store(true, Ordering::SeqCst);
    sibling
        .join()
        .expect("sibling join")
        .expect("sibling import");
}

/// Publish gate releasing once `parties` callers arrive — both
/// imports have already observed `NotFound` before either publish
/// runs, so the atomic `CreateNew` decides exactly one winner.
struct PublishRace {
    parties: usize,
    arrived: AtomicUsize,
    destination_exists: AtomicUsize,
}

impl BlobPublisher for PublishRace {
    fn publish(
        &self,
        staged_source: &std::path::Path,
        expected: &ContentDigest,
        expected_len: u64,
        destination: &std::path::Path,
        durability: synvelis_library::PublishDurability,
        cx: &ProviderContext,
    ) -> Result<synvelis_library::BlobPublishReceipt, BlobPublishError> {
        self.arrived.fetch_add(1, Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.arrived.load(Ordering::SeqCst) < self.parties && Instant::now() < deadline {
            std::thread::yield_now();
        }
        match StagedBlobPublisher.publish(
            staged_source,
            expected,
            expected_len,
            destination,
            durability,
            cx,
        ) {
            Err(BlobPublishError::Publish(f))
                if f.kind == PublishFailureKind::DestinationExists =>
            {
                self.destination_exists.fetch_add(1, Ordering::SeqCst);
                Err(BlobPublishError::Publish(f))
            }
            other => other,
        }
    }
}

/// Same-digest concurrent imports must converge through the
/// content-addressed reuse path — the `CreateNew` loser observes the
/// winner's verified blob instead of terminating
/// `recoverable{publish-failed}` (synvelis#1001).
#[test]
fn concurrent_same_digest_imports_converge_to_reuse() {
    let tree = TempTree::new("imp-pubrace");
    let provider = ScriptedProvider {
        id: pid(3),
        bytes: b"same-digest-for-two-imports".to_vec(),
        chunk: 4096,
        digest_override: None,
    };
    let store = store(&tree);
    let blobs = LocalBlobDir::new(store.blob_dir());
    let publisher = PublishRace {
        parties: 2,
        arrived: AtomicUsize::new(0),
        destination_exists: AtomicUsize::new(0),
    };
    let results: Vec<_> = std::thread::scope(|s| {
        [31u128, 32]
            .iter()
            .enumerate()
            .map(|(i, raw)| {
                let provider = &provider;
                let store = &store;
                let blobs = &blobs;
                let publisher = &publisher;
                s.spawn(move || {
                    let mut c = ProjectController::new(
                        Project::new(ProjectId::new(1), "p"),
                        Box::new(CounterIdGenerator::new(1_000_000 + 1_000_000 * i as u128)),
                    );
                    let it = ImportIntent {
                        import_id: ImportId::new(*raw),
                        expected_project_revision: ProjectRevision(0),
                        source: provider.pin_for(),
                        target: None,
                    };
                    import_verified(provider, &it, store, blobs, publisher, &mut c, &cx())
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().expect("join"))
            .collect()
    });

    // The race must actually fire: exactly one `CreateNew` loser.
    assert_eq!(
        publisher.destination_exists.load(Ordering::SeqCst),
        1,
        "exactly one publish must lose the atomic create"
    );
    let outs: Vec<_> = results
        .into_iter()
        .map(|r| r.expect("same-digest imports converge"))
        .collect();
    assert_eq!(outs.len(), 2);
    assert_eq!(outs[0].content_digest, outs[1].content_digest);
    assert_eq!(outs[0].blob.identity, outs[1].blob.identity);
    assert_eq!(outs[0].blob.destination, outs[1].blob.destination);
    assert_ne!(outs[0].commit.asset_id, outs[1].commit.asset_id);
    assert_ne!(outs[0].commit.source_id, outs[1].commit.source_id);
    let created = outs
        .iter()
        .filter(|o| o.blob.materialized == BlobMaterialization::Created)
        .count();
    let reused = outs
        .iter()
        .filter(|o| o.blob.materialized == BlobMaterialization::Reused)
        .count();
    assert_eq!((created, reused), (1, 1));
}

// ── LIB-IMPORT-08: real process crash → cross-process resume ─────

const CRASH_DIR_ENV: &str = "SYNVELIS_LIB_IMPORT_CRASH_DIR";
const CRASH_MODE_ENV: &str = "SYNVELIS_LIB_IMPORT_CRASH_MODE";

/// `ProjectBlobStore` wrapper that terminates the process on the
/// `kill_on`-th `stat` call — installed only inside the crash child.
struct StatKillStore {
    inner: LocalBlobDir,
    kill_on: usize,
    calls: AtomicUsize,
}

impl ProjectBlobStore for StatKillStore {
    fn open(&self, object: &ObjectIdentity) -> Result<BlobObject, ProviderError> {
        self.inner.open(object)
    }

    fn stat(&self, object: &ObjectIdentity) -> Result<u64, ProviderError> {
        if self.calls.fetch_add(1, Ordering::SeqCst) + 1 == self.kill_on {
            std::process::exit(1);
        }
        self.inner.stat(object)
    }
}

/// Delegates to the real publisher, then terminates the process
/// before returning the receipt — models a crash after the blob
/// landed but before the publish outcome was recorded (the
/// acknowledgement was lost with the process).
struct CrashAfterPublish;

impl BlobPublisher for CrashAfterPublish {
    fn publish(
        &self,
        staged_source: &std::path::Path,
        expected: &ContentDigest,
        expected_len: u64,
        destination: &std::path::Path,
        durability: synvelis_library::PublishDurability,
        cx: &ProviderContext,
    ) -> Result<synvelis_library::BlobPublishReceipt, BlobPublishError> {
        StagedBlobPublisher.publish(
            staged_source,
            expected,
            expected_len,
            destination,
            durability,
            cx,
        )?;
        std::process::exit(1)
    }
}

/// The crashing half of [`subprocess_crash_during_publish_or_commit_resumes_across_processes`]:
/// runs the import against the parent's on-disk fixture and dies at
/// the mode's crash point. Never returns — a missing fault
/// injection exits non-zero so the parent fails closed.
fn import_crash_child(mode: &str, root: &std::path::Path) {
    let (file, import_raw) = match mode {
        "ack-lost" => ("crash-ack.bin", 201u128),
        "pre-commit" => ("crash-precommit.bin", 202u128),
        other => panic!("unknown crash mode {other}"),
    };
    let provider = LocalFolderProvider::new(pid(1), root).expect("child provider");
    let pin = provider.pin(&aref(pid(1), file), &cx()).expect("child pin");
    let store = ImportStore::new(root.join("staging"), root.join("media"));
    let it = ImportIntent {
        import_id: ImportId::new(import_raw),
        expected_project_revision: ProjectRevision(0),
        source: pin,
        target: None,
    };
    let mut c = controller();
    match mode {
        // The blob lands on disk; the process dies before the publish
        // receipt returns — the manifest never records Published.
        "ack-lost" => {
            let _ = import_verified(
                &provider,
                &it,
                &store,
                &LocalBlobDir::new(store.blob_dir()),
                &CrashAfterPublish,
                &mut c,
                &cx(),
            );
        }
        // Publish completes and the manifest records Published; the
        // process dies at the pre-commit blob re-stat (stat #2 —
        // #1 was publish_blob's pre-publish existence check) before
        // the project commit is attempted.
        "pre-commit" => {
            let blobs = StatKillStore {
                inner: LocalBlobDir::new(store.blob_dir()),
                kill_on: 2,
                calls: AtomicUsize::new(0),
            };
            let _ = import_verified(
                &provider,
                &it,
                &store,
                &blobs,
                &StagedBlobPublisher,
                &mut c,
                &cx(),
            );
        }
        _ => unreachable!("mode validated above"),
    }
    std::process::exit(2);
}

/// One crash-mode round trip of
/// [`subprocess_crash_during_publish_or_commit_resumes_across_processes`]:
/// spawn the child, assert it died mid-import, then resume the same
/// `ImportId` in this process from manifest + on-disk state alone.
fn crash_mode_roundtrip(
    exe: &std::path::Path,
    mode: &str,
    file: &str,
    import_raw: u128,
    parked_stage: ImportStage,
    materialized: BlobMaterialization,
) {
    let tree = TempTree::new(&format!("imp-crash-{mode}"));
    let payload: Vec<u8> = (0..40_000u32)
        .map(|i| u8::try_from(i % 253).unwrap())
        .collect();
    tree.write(file, &payload);

    let out = std::process::Command::new(exe)
        .arg("subprocess_crash_during_publish_or_commit_resumes_across_processes")
        .arg("--exact")
        .env(CRASH_DIR_ENV, tree.path())
        .env(CRASH_MODE_ENV, mode)
        .output()
        .expect("spawn crash child");
    assert!(
        !out.status.success(),
        "child must die mid-import ({mode}): status={:?} stderr={}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );

    // Durable state survived the process boundary: the manifest
    // parks at the stage the crash point implies, the measured
    // blob is on disk, and nothing was committed — the child's
    // in-memory project died with it.
    let provider = LocalFolderProvider::new(pid(1), tree.path()).unwrap();
    let mut c = controller();
    let store = store(&tree);
    let it = ImportIntent {
        import_id: ImportId::new(import_raw),
        expected_project_revision: ProjectRevision(0),
        source: provider.pin(&aref(pid(1), file), &cx()).unwrap(),
        target: None,
    };
    let manifest: ImportManifest = serde_json::from_slice(
        &fs::read(store.staging_dir(it.import_id).join("import-manifest.json"))
            .expect("manifest survives crash"),
    )
    .expect("manifest parses");
    assert_eq!(manifest.stage, parked_stage, "{mode}");
    assert_eq!(manifest.import_id, it.import_id, "{mode}");
    let digest = manifest.content_digest.clone().expect("digest measured");
    assert!(store.blob_path(&digest).exists(), "{mode}: blob on disk");

    // Resume in this process: only the manifest + on-disk blob
    // carry state across the crash.
    let blob_store = LocalBlobDir::new(store.blob_dir());
    let out = import_verified(
        &provider,
        &it,
        &store,
        &blob_store,
        &StagedBlobPublisher,
        &mut c,
        &cx(),
    )
    .expect("cross-process resume");
    assert_eq!(out.commit.revision, c.live_revision(), "{mode}");
    assert_eq!(out.blob.materialized, materialized, "{mode}");
    // The IDs the dead process reserved are the ones that commit.
    assert_eq!(out.commit.asset_id, manifest.asset_id, "{mode}");
    assert_eq!(out.commit.source_id, manifest.source_id, "{mode}");
    assert_eq!(c.live().applied_imports.len(), 1, "{mode}");
    assert_eq!(c.live().assets.len(), 1, "{mode}");
    assert_eq!(c.live().sources.len(), 1, "{mode}");

    let jobs = inspect_imports(&store, c.live()).unwrap();
    assert_eq!(jobs[0].stage, ImportStage::Committed, "{mode}");
    assert!(jobs[0].applied, "{mode}");
}

/// LIB-IMPORT-08 headless evidence: a real subprocess dies mid-import
/// (publish outcome lost / pre-commit crash), and a *different*
/// process — holding only the on-disk manifest, blob store, and
/// fixture — resumes the same `ImportId` to a single committed
/// import. Reserved IDs drawn by the dead process are the ones that
/// commit.
#[test]
fn subprocess_crash_during_publish_or_commit_resumes_across_processes() {
    // Child dispatch: this test binary re-executed with the env
    // guard runs the crashing import instead of the parent flow.
    if let (Ok(dir), Ok(mode)) = (std::env::var(CRASH_DIR_ENV), std::env::var(CRASH_MODE_ENV)) {
        import_crash_child(&mode, std::path::Path::new(&dir));
        return;
    }

    let exe = std::env::current_exe().expect("test exe");
    // Blob published but unrecorded: resume reuses it (Reused).
    crash_mode_roundtrip(
        &exe,
        "ack-lost",
        "crash-ack.bin",
        201,
        ImportStage::Verified,
        BlobMaterialization::Reused,
    );
    // Manifest Published, crash before commit: resume skips publish
    // and commits (Created, recorded by the child).
    crash_mode_roundtrip(
        &exe,
        "pre-commit",
        "crash-precommit.bin",
        202,
        ImportStage::Published,
        BlobMaterialization::Created,
    );
}

#[test]
fn verified_buffer_publishes_real_bytes_create_new_and_refuses_existing() {
    use synvelis_library::PublishDurability;

    let tree = TempTree::new("verified-buffer-create-new");
    let store = store(&tree);
    // Cross a real publisher copy chunk; the staged bytes and their readback
    // must have the exact complete SHA-256 and length.
    let bytes: Vec<u8> = (0_u8..=255).cycle().take(70_012).collect();
    let digest = sha256_of(&bytes);
    let destination = store.blob_path(&digest);
    let publish = || {
        StagedBlobPublisher.publish_verified_buffer(
            &bytes,
            &digest,
            &destination,
            PublishDurability::FileSync,
            &cx(),
        )
    };
    let receipt = publish().expect("verified immutable buffer publishes");
    assert_eq!(receipt.destination, destination);
    assert_eq!(receipt.directory_sync, DirectorySync::NotRequested);
    assert_eq!(fs::read(&destination).unwrap(), bytes);
    // A caller may reconcile identical existing bytes through the normal
    // store reader. This write path itself never silently reuses a filename.
    assert!(matches!(publish(), Err(BlobPublishError::Publish(failure))
        if failure.kind == PublishFailureKind::DestinationExists
            && failure.effect == PublishEffect::NotPublished));

    // A corrupt occupant at the content-named path must never be overwritten.
    fs::write(&destination, b"foreign occupant").unwrap();
    assert!(matches!(publish(), Err(BlobPublishError::Publish(failure))
        if failure.kind == PublishFailureKind::DestinationExists
            && failure.effect == PublishEffect::NotPublished));
    assert_eq!(fs::read(&destination).unwrap(), b"foreign occupant");
}

#[test]
fn verified_buffer_refuses_invalid_budget_or_digest_before_any_filesystem_effect() {
    use synvelis_library::PublishDurability;

    let tree = TempTree::new("verified-buffer-refusal");
    let store = store(&tree);
    let bytes = b"not authorized to publish yet";
    let correct = sha256_of(bytes);
    let target = store.blob_path(&correct);
    let wrong = sha256_of(b"other digest");
    let run = |payload: &[u8], expected: &ContentDigest, context: &ProviderContext| {
        StagedBlobPublisher.publish_verified_buffer(
            payload,
            expected,
            &target,
            PublishDurability::FileSync,
            context,
        )
    };
    assert!(matches!(
        run(bytes, &wrong, &cx()),
        Err(BlobPublishError::IntegrityMismatch(_))
    ));
    assert!(matches!(
        run(&[], &sha256_of(&[]), &cx()),
        Err(BlobPublishError::IntegrityMismatch(_))
    ));

    let mut too_small = cx();
    too_small.limits.max_bytes = u64::try_from(bytes.len() - 1).unwrap();
    assert!(
        matches!(run(bytes, &correct, &too_small), Err(BlobPublishError::Interrupted(error))
        if error.kind() == ProviderErrorKind::BudgetExceeded)
    );

    // The finite buffer cap applies even when the provider budget is larger.
    let capped = vec![0_u8; 8 * 1024 * 1024 + 1];
    assert!(
        matches!(run(&capped, &correct, &cx()), Err(BlobPublishError::Interrupted(error))
        if error.kind() == ProviderErrorKind::BudgetExceeded)
    );

    let cancelled = cx();
    cancelled.cancel.cancel();
    assert!(
        matches!(run(bytes, &correct, &cancelled), Err(BlobPublishError::Interrupted(error))
        if error.kind() == ProviderErrorKind::Cancelled)
    );
    assert!(!target.exists());
    assert!(
        !store.media_root().exists(),
        "refusal must precede parent creation"
    );
}

#[test]
fn verified_buffer_does_not_adopt_media_and_rootless_gc_refuses() {
    use synvelis_library::PublishDurability;

    let tree = TempTree::new("verified-buffer-orphan");
    let store = store(&tree);
    let shared_bytes = b"verified shared diagnostic bytes";
    let orphan_bytes = b"verified orphan diagnostic bytes";
    let shared = sha256_of(shared_bytes);
    let orphan = sha256_of(orphan_bytes);
    for (bytes, digest) in [(&shared_bytes[..], &shared), (&orphan_bytes[..], &orphan)] {
        StagedBlobPublisher
            .publish_verified_buffer(
                bytes,
                digest,
                &store.blob_path(digest),
                PublishDurability::FileSync,
                &cx(),
            )
            .unwrap();
    }
    let foreign = store.blob_dir().join("sha256").join("foreign-note.txt");
    fs::write(&foreign, b"outside collector namespace").unwrap();
    let mut controller = controller();
    assert!(
        controller.live().assets.is_empty(),
        "publication itself must not register an asset"
    );
    for _ in 0..2 {
        controller
            .apply(Command {
                expected_revision: controller.live_revision(),
                op: ProjectOp::RegisterAsset {
                    digest: shared.to_string(),
                },
            })
            .unwrap();
    }
    assert!(controller.undo().unwrap());
    assert_eq!(controller.live().assets.len(), 1);

    // This publisher created bytes, not an import manifest or a retaining
    // lease. Both raw blobs survive because this incomplete sweep is refused.
    assert!(
        inspect_imports(&store, controller.live())
            .unwrap()
            .is_empty()
    );
    assert!(!store.staging_root().exists());
    assert_rootless_gc_refused(&store, controller.live());
    assert_eq!(fs::read(store.blob_path(&shared)).unwrap(), shared_bytes);
    assert_eq!(fs::read(store.blob_path(&orphan)).unwrap(), orphan_bytes);
    assert_eq!(fs::read(foreign).unwrap(), b"outside collector namespace");
    assert!(
        inspect_imports(&store, controller.live())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn rootless_gc_never_unlinks_a_blob_or_applied_manifest() {
    let tree = TempTree::new("imp-gc-red-temp");
    tree.write("source.bin", b"verified committed fixture");
    let provider = LocalFolderProvider::new(pid(1), tree.path()).unwrap();
    let mut editor = controller();
    let it = intent(&provider, 9401, "source.bin", 0);
    let imported = run(&provider, &it, &tree, &mut editor).unwrap();
    let store = store(&tree);
    let manifest = store.staging_dir(it.import_id).join("import-manifest.json");
    let original_manifest = fs::read(&manifest).unwrap();
    let jobs = inspect_imports(&store, editor.live()).unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].import_id, it.import_id);
    assert_eq!(jobs[0].stage, ImportStage::Committed);
    assert!(jobs[0].applied);
    let scratch = b"separate verified scratch fixture";
    let scratch_digest = sha256_of(scratch);
    let scratch_path = store.blob_path(&scratch_digest);
    StagedBlobPublisher
        .publish_verified_buffer(
            scratch,
            &scratch_digest,
            &scratch_path,
            synvelis_library::PublishDurability::FileSync,
            &cx(),
        )
        .unwrap();
    assert_eq!(fs::read(&scratch_path).unwrap().as_slice(), scratch);

    // Fixture-owned filesystem only. Inspect actual bytes BEFORE requiring
    // the new typed refusal, so a RED run shows the old mutating effect.
    let outcome = gc_orphans(&store, editor.live());
    let after_scratch = fs::read(&scratch_path);
    let after_manifest = fs::read(&manifest);
    let after_import = fs::read(store.blob_path(&imported.content_digest));
    assert!(
        after_scratch.as_deref().ok() == Some(scratch.as_slice())
            && after_manifest.as_deref().ok() == Some(original_manifest.as_slice())
            && after_import.as_deref().ok() == Some(b"verified committed fixture".as_slice()),
        "rootless GC changed real fixture bytes before the refusal check: \
         scratch_digest={scratch_digest}, scratch={after_scratch:?}, \
         manifest={after_manifest:?}, imported={after_import:?}, collector={outcome:?}"
    );
    let error = outcome.expect_err("rootless GC must refuse incomplete scope");
    assert!(
        matches!(
            &error,
            ImportError::JobState { detail }
                if detail
                    == "orphan GC refused: complete roots and a current exclusive writer lease are required"
        ),
        "{error}"
    );
}

// ── strict recovery-read API (synvelis#89) ───────────────────────

fn rewrite_manifest_value(
    path: &std::path::Path,
    base: &[u8],
    mutate: impl FnOnce(&mut serde_json::Value),
) {
    let mut value: serde_json::Value = serde_json::from_slice(base).expect("parse manifest");
    mutate(&mut value);
    fs::write(path, serde_json::to_vec_pretty(&value).unwrap()).expect("rewrite manifest");
}

fn corrupt_recovery_detail(store: &ImportStore, import_id: ImportId) -> String {
    match read_import_recovery(store, import_id) {
        Err(ImportRecoveryError::Corrupt { detail, .. }) => detail,
        other => panic!("expected corrupt recovery read, got {other:?}"),
    }
}

fn published_stale_fixture(
    name: &str,
    import_raw: u128,
    payload: &[u8],
) -> (
    TempTree,
    LocalFolderProvider,
    ProjectController,
    ImportIntent,
) {
    let tree = TempTree::new(name);
    tree.write("payload.bin", payload);
    let provider = LocalFolderProvider::new(pid(1), tree.path()).unwrap();
    let mut c = controller();
    c.apply(Command {
        expected_revision: c.live_revision(),
        op: ProjectOp::AddTrack {
            name: "advance".into(),
        },
    })
    .unwrap();
    let it = intent(&provider, import_raw, "payload.bin", 0);
    let err = run(&provider, &it, &tree, &mut c).unwrap_err();
    assert!(
        matches!(err, ImportError::StaleRevision { .. }),
        "fixture must publish then hit stale revision, got {err:?}"
    );
    let jobs = inspect_imports(&store(&tree), c.live()).unwrap();
    let job = jobs
        .iter()
        .find(|j| j.import_id == it.import_id)
        .expect("published job row");
    assert_eq!(job.stage, ImportStage::Published);
    (tree, provider, c, it)
}

fn write_store_blob(store: &ImportStore, digest: &ContentDigest, bytes: &[u8]) {
    let path = store.blob_path(digest);
    fs::create_dir_all(path.parent().unwrap()).expect("blob parent");
    fs::write(path, bytes).expect("write store blob");
}

#[test]
fn recovery_read_returns_the_validated_manifest_intent() {
    let tree = TempTree::new("imp-recovery-read");
    tree.write("a.bin", b"recovery-read-bytes");
    let provider = LocalFolderProvider::new(pid(1), tree.path()).unwrap();
    let mut c = controller();
    c.apply(Command {
        expected_revision: c.live_revision(),
        op: ProjectOp::AddTrack { name: "A".into() },
    })
    .unwrap();
    let track = c.live().tracks.keys().next().copied().unwrap();
    c.apply(Command {
        expected_revision: c.live_revision(),
        op: ProjectOp::AddLane { track_id: track },
    })
    .unwrap();
    let lane = c.live().lanes.keys().next().copied().unwrap();
    let mut it = intent(&provider, 301, "a.bin", c.live_revision().0);
    it.target = Some(dummy_target(track, lane));
    let out = run(&provider, &it, &tree, &mut c).expect("import");

    let store = store(&tree);
    let recovery = read_import_recovery(&store, it.import_id).expect("recovery read");
    let recovered = recovery.intent();
    assert_eq!(recovered.import_id, it.import_id);
    assert_eq!(
        recovered.expected_project_revision,
        it.expected_project_revision
    );
    assert_eq!(recovered.source, it.source);
    assert_eq!(recovered.target, it.target);
    assert!(
        recovered.target.is_some(),
        "target must survive the round-trip"
    );
    assert_eq!(recovery.manifest.asset_id, out.commit.asset_id);
    assert_eq!(recovery.manifest.source_id, out.commit.source_id);
    assert_eq!(recovery.manifest.clip_id, out.commit.clip_id);
    assert_eq!(
        recovery.manifest.content_digest,
        Some(sha256_of(b"recovery-read-bytes"))
    );
    assert_eq!(
        recovery.manifest.byte_len,
        b"recovery-read-bytes".len() as u64
    );
    assert_eq!(recovery.manifest.stage, ImportStage::Committed);

    // Clip target and reserved clip identity are one reservation
    // contract: a manifest that keeps only half of it is corrupt.
    let path = store.staging_dir(it.import_id).join("import-manifest.json");
    let base = fs::read(&path).expect("manifest bytes");
    rewrite_manifest_value(&path, &base, |v| {
        v["clip_id"] = serde_json::Value::Null;
    });
    assert!(
        corrupt_recovery_detail(&store, it.import_id).contains("reserved clip"),
        "target without its reserved clip id must be rejected"
    );
    fs::write(&path, &base).expect("restore manifest");
    assert!(read_import_recovery(&store, it.import_id).is_ok());
}

#[test]
fn recovery_read_rejects_pin_digest_and_size_mismatches() {
    let tree = TempTree::new("imp-recovery-pin-mismatch");
    let payload = b"pin-relationship-bytes";
    tree.write("a.bin", payload);
    let provider = LocalFolderProvider::new(pid(1), tree.path()).unwrap();
    let mut c = controller();
    let it = intent(&provider, 304, "a.bin", 0);
    run(&provider, &it, &tree, &mut c).expect("import");
    let store = store(&tree);
    let path = store.staging_dir(it.import_id).join("import-manifest.json");
    let base = fs::read(&path).expect("manifest bytes");
    let other = sha256_of(b"other-pin-relationship-bytes");

    rewrite_manifest_value(&path, &base, |v| {
        v["content_digest"] = serde_json::json!(other.to_string());
    });
    assert!(
        corrupt_recovery_detail(&store, it.import_id).contains("measured digest"),
        "content digest substitution must be rejected"
    );

    rewrite_manifest_value(&path, &base, |v| {
        v["source"]["expected_size"] = serde_json::json!(payload.len() as u64 + 1);
    });
    assert!(
        corrupt_recovery_detail(&store, it.import_id).contains("expected_size"),
        "pin size mismatch must be rejected"
    );

    rewrite_manifest_value(&path, &base, |v| {
        v["source"]["digest_hint"] = serde_json::json!(other.to_string());
    });
    assert!(
        corrupt_recovery_detail(&store, it.import_id).contains("digest hint"),
        "digest hint/proof mismatch must be rejected"
    );

    rewrite_manifest_value(&path, &base, |v| {
        v["source"]["proof"]["token"]["digest"] = serde_json::json!(other.to_string());
    });
    assert!(
        corrupt_recovery_detail(&store, it.import_id).contains("digest hint")
            || corrupt_recovery_detail(&store, it.import_id).contains("measured digest"),
        "content-hash proof mismatch must be rejected"
    );

    rewrite_manifest_value(&path, &base, |v| {
        v["source"]["object_identity"] = serde_json::json!(other.to_string());
    });
    assert!(
        read_import_recovery(&store, it.import_id).is_ok(),
        "object identity is provider-opaque and must not be reinterpreted as digest evidence"
    );

    fs::write(&path, &base).expect("restore manifest");
    assert!(read_import_recovery(&store, it.import_id).is_ok());
}

#[test]
fn published_manifest_cannot_substitute_another_valid_blob() {
    let payload = b"original-published-bytes";
    let (tree, provider, mut c, it) = published_stale_fixture("imp-substitute", 305, payload);
    let store = store(&tree);
    rebase_import(&store, it.import_id, c.live_revision(), c.live()).expect("rebase");
    // The attacker-controlled edit names another *valid* store blob.
    // The blob exists and matches the substituted digest, so a
    // stat-only or blob-only check would commit the wrong content.
    let q_bytes = b"substitute-published-bytes";
    let q_digest = sha256_of(q_bytes);
    write_store_blob(&store, &q_digest, q_bytes);
    let path = store.staging_dir(it.import_id).join("import-manifest.json");
    let base = fs::read(&path).expect("manifest bytes");
    rewrite_manifest_value(&path, &base, |v| {
        v["content_digest"] = serde_json::json!(q_digest.to_string());
    });

    assert!(
        corrupt_recovery_detail(&store, it.import_id).contains("measured digest"),
        "strict recovery read must reject the substitution"
    );
    let err = run(&provider, &it, &tree, &mut c).unwrap_err();
    assert!(
        matches!(err, ImportError::Corrupt { .. }),
        "pipeline consumption must reject the substitution, got {err:?}"
    );
    assert!(!c.live().applied_imports.contains_key(&it.import_id));
    assert_eq!(c.live().assets.len(), 0);
}

#[test]
fn recovery_read_has_typed_missing_corrupt_foreign_unknown_format_and_unknown_field_failures() {
    let tree = TempTree::new("imp-recovery-invalid");
    tree.write("a.bin", b"recovery-invalid-bytes");
    let provider = LocalFolderProvider::new(pid(1), tree.path()).unwrap();
    let mut c = controller();
    let it = intent(&provider, 302, "a.bin", 0);
    run(&provider, &it, &tree, &mut c).expect("import");
    let store = store(&tree);
    let path = store.staging_dir(it.import_id).join("import-manifest.json");
    let original = fs::read(&path).expect("manifest bytes");

    let missing_id = ImportId::new(399);
    assert!(matches!(
        read_import_recovery(&store, missing_id),
        Err(ImportRecoveryError::Missing { import_id }) if import_id == missing_id
    ));

    fs::write(&path, "{not-json").expect("corrupt manifest");
    assert!(matches!(
        read_import_recovery(&store, it.import_id),
        Err(ImportRecoveryError::Corrupt { import_id, .. }) if import_id == it.import_id
    ));

    fs::write(&path, &original).expect("restore manifest");
    let mut foreign: serde_json::Value = serde_json::from_slice(&original).expect("parse manifest");
    foreign["import_id"] = serde_json::json!(ImportId::new(303).to_tagged());
    fs::write(&path, serde_json::to_vec_pretty(&foreign).unwrap()).expect("foreign manifest");
    assert!(matches!(
        read_import_recovery(&store, it.import_id),
        Err(ImportRecoveryError::ForeignImportId { requested, found })
            if requested == it.import_id && found == ImportId::new(303)
    ));

    fs::write(&path, &original).expect("restore manifest");
    let mut unknown: serde_json::Value = serde_json::from_slice(&original).expect("parse manifest");
    unknown["format_version"] = serde_json::json!(999);
    fs::write(&path, serde_json::to_vec_pretty(&unknown).unwrap()).expect("unknown format");
    assert!(matches!(
        read_import_recovery(&store, it.import_id),
        Err(ImportRecoveryError::UnknownFormat {
            import_id,
            format_version: 999,
        }) if import_id == it.import_id
    ));
    let err = run(&provider, &it, &tree, &mut c).unwrap_err();
    assert!(
        matches!(err, ImportError::Corrupt { .. }),
        "pipeline consumption must reject an unknown format too, got {err:?}"
    );

    fs::write(&path, &original).expect("restore manifest");
    let mut unknown_field: serde_json::Value =
        serde_json::from_slice(&original).expect("parse manifest");
    unknown_field["future_extension"] = serde_json::json!({"opaque": true});
    fs::write(&path, serde_json::to_vec_pretty(&unknown_field).unwrap())
        .expect("unknown-field manifest");
    assert!(
        matches!(
            read_import_recovery(&store, it.import_id),
            Err(ImportRecoveryError::UnknownField { import_id, field })
                if import_id == it.import_id && field == "future_extension"
        ),
        "unknown fields must fail closed with their own typed failure"
    );

    fs::write(&path, &original).expect("restore manifest");
    let mut inconsistent: serde_json::Value =
        serde_json::from_slice(&original).expect("parse manifest");
    inconsistent["byte_len"] = serde_json::json!(0);
    fs::write(&path, serde_json::to_vec_pretty(&inconsistent).unwrap())
        .expect("inconsistent manifest");
    assert!(matches!(
        read_import_recovery(&store, it.import_id),
        Err(ImportRecoveryError::Corrupt { import_id, .. }) if import_id == it.import_id
    ));

    fs::write(&path, &original).expect("restore manifest");
    let mut empty_digest: serde_json::Value =
        serde_json::from_slice(&original).expect("parse manifest");
    empty_digest["content_digest"] = serde_json::json!(sha256_of(b"").to_string());
    fs::write(&path, serde_json::to_vec_pretty(&empty_digest).unwrap())
        .expect("empty-digest manifest");
    assert!(
        matches!(
            read_import_recovery(&store, it.import_id),
            Err(ImportRecoveryError::Corrupt { import_id, .. }) if import_id == it.import_id
        ),
        "a non-empty payload may not carry the empty-input digest"
    );

    fs::write(&path, &original).expect("restore manifest");
    let mut missing_evidence: serde_json::Value =
        serde_json::from_slice(&original).expect("parse manifest");
    missing_evidence["materialized"] = serde_json::Value::Null;
    fs::write(&path, serde_json::to_vec_pretty(&missing_evidence).unwrap())
        .expect("missing-evidence manifest");
    assert!(matches!(
        read_import_recovery(&store, it.import_id),
        Err(ImportRecoveryError::Corrupt { import_id, .. }) if import_id == it.import_id
    ));

    fs::write(&path, &original).expect("restore manifest");
    assert!(read_import_recovery(&store, it.import_id).is_ok());
}

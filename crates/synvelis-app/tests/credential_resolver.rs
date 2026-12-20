//! synvelis#781 — production credential resolver attachment and typed
//! failure evidence.
//!
//! The probe provider is credential-aware like a remote provider: it
//! requires `ProviderContext.credentials`, resolves one fixed key at
//! use time, and records only booleans/kinds — never the sentinel
//! secret. Assertions are independent oracles over resolver identity,
//! ledger wire projections, and durable artifact bytes.

mod common;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::library::*;
use ruviform_ui::BackendReport;
use serde_json::{Value, json};

use synvelis_app::{
    AssetCredentialResolver, CredentialEntryState, CredentialStore, CredentialStoreFailure,
    LibraryImportServices, SynvelisApp, encode_credential_envelope,
};
use synvelis_library::{
    AssetProvider, BrowsePage, BrowseRequest, ByteRange, Coverage, CredentialKey,
    CredentialResolver, EntryKind, PinnedAssetRef, PinnedRead, PrincipalId, ProviderCapabilities,
    ProviderContext, ProviderDescriptor, ProviderError, ProviderErrorKind, ProviderId,
    ProviderKind, ProviderRegistry, RemoteAssetRef, SearchQuery,
};
use synvelis_workspace::LibraryBackend;

const KEY_TEXT: &str = "sv781/test-credential";
const SECRET: &str = "Bearer sv781-sentinel-secret-do-not-persist";

fn credential_key() -> CredentialKey {
    CredentialKey::new(KEY_TEXT).expect("static credential key")
}

#[derive(Default)]
struct MemoryCredentialStore {
    entries: Mutex<HashMap<String, String>>,
    failure: Mutex<Option<CredentialStoreFailure>>,
    reads: AtomicUsize,
}

impl MemoryCredentialStore {
    fn with_active_secret() -> Self {
        let store = Self::default();
        store.insert_active(SECRET);
        store
    }

    fn insert_active(&self, secret: &str) {
        let encoded = encode_credential_envelope(CredentialEntryState::Active, None, secret)
            .expect("active test envelope");
        self.entries
            .lock()
            .expect("entries lock")
            .insert(KEY_TEXT.to_string(), encoded);
    }

    fn insert_enveloped(&self, state: CredentialEntryState, expires_at: Option<u64>, secret: &str) {
        let encoded = encode_credential_envelope(state, expires_at, secret).expect("test envelope");
        self.entries
            .lock()
            .expect("entries lock")
            .insert(KEY_TEXT.to_string(), encoded);
    }

    fn remove(&self) {
        self.entries.lock().expect("entries lock").remove(KEY_TEXT);
    }

    fn set_failure(&self, failure: CredentialStoreFailure) {
        *self.failure.lock().expect("failure lock") = Some(failure);
    }

    fn read_count(&self) -> usize {
        self.reads.load(Ordering::SeqCst)
    }
}

impl CredentialStore for MemoryCredentialStore {
    fn read_credential(
        &self,
        key: &CredentialKey,
    ) -> Result<Option<String>, CredentialStoreFailure> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        if let Some(failure) = *self.failure.lock().expect("failure lock") {
            return Err(failure);
        }
        Ok(self
            .entries
            .lock()
            .expect("entries lock")
            .get(key.as_str())
            .cloned())
    }
}

#[derive(Debug)]
struct ProbeObservation {
    operation: &'static str,
    had_resolver: bool,
    same_resolver: bool,
    secret_matches: bool,
    error_kind: Option<ProviderErrorKind>,
}

/// A credential-aware provider probe. It delegates the ordinary asset
/// behavior to the shared fake after resolving credentials itself, so
/// the evidence tests the production context boundary rather than a
/// credential-injecting middleware.
struct CredentialProbeProvider {
    inner: FakeProvider,
    expected_resolver: Arc<dyn CredentialResolver>,
    key: CredentialKey,
    observations: Arc<Mutex<Vec<ProbeObservation>>>,
}

impl CredentialProbeProvider {
    fn new(
        inner: FakeProvider,
        expected_resolver: Arc<dyn CredentialResolver>,
        observations: Arc<Mutex<Vec<ProbeObservation>>>,
    ) -> Self {
        Self {
            inner,
            expected_resolver,
            key: credential_key(),
            observations,
        }
    }

    fn resolve_for(
        &self,
        operation: &'static str,
        cx: &ProviderContext,
    ) -> Result<(), ProviderError> {
        let Some(resolver) = cx.credentials.as_ref() else {
            let err = ProviderError::new(
                ProviderErrorKind::CredentialMissing,
                "provider context carries no credential resolver",
            );
            self.observations
                .lock()
                .expect("probe observations")
                .push(ProbeObservation {
                    operation,
                    had_resolver: false,
                    same_resolver: false,
                    secret_matches: false,
                    error_kind: Some(err.kind()),
                });
            return Err(err);
        };
        let same_resolver = Arc::ptr_eq(resolver, &self.expected_resolver);
        let resolution = resolver.resolve(&self.key);
        let secret_matches = resolution
            .as_ref()
            .is_ok_and(|credential| credential.context() == SECRET);
        let error_kind = resolution.as_ref().err().map(ProviderError::kind);
        self.observations
            .lock()
            .expect("probe observations")
            .push(ProbeObservation {
                operation,
                had_resolver: true,
                same_resolver,
                secret_matches,
                error_kind,
            });
        resolution.map(|_| ())
    }
}

impl AssetProvider for CredentialProbeProvider {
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
        req: &BrowseRequest,
        cx: &ProviderContext,
    ) -> Result<BrowsePage, ProviderError> {
        self.resolve_for("browse", cx)?;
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
        self.resolve_for("open_pinned", cx)?;
        self.inner.open_pinned(pin, cx)
    }

    fn search(
        &self,
        query: &SearchQuery,
        cx: &ProviderContext,
    ) -> Result<BrowsePage, ProviderError> {
        self.inner.search(query, cx)
    }

    fn open_preview(
        &self,
        asset: &RemoteAssetRef,
        range: Option<ByteRange>,
        cx: &ProviderContext,
    ) -> Result<PinnedRead, ProviderError> {
        self.resolve_for("open_preview", cx)?;
        self.inner.open_preview(asset, range, cx)
    }
}

fn temp_root(tag: &str) -> PathBuf {
    let root = synvelis_test_support::test_tmp_dir().join(format!(
        "sv781-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).expect("test temp root");
    root
}

struct Fixture {
    app: SynvelisApp,
    root: PathBuf,
    project_dir: PathBuf,
    import_dir: PathBuf,
    store: Arc<MemoryCredentialStore>,
    observations: Arc<Mutex<Vec<ProbeObservation>>>,
}

fn credential_fixture(tag: &str) -> Fixture {
    let root = temp_root(tag);
    let import_dir = root.join("import-store");
    let project_dir = root.join("project");
    let store = Arc::new(MemoryCredentialStore::with_active_secret());
    let resolver: Arc<dyn CredentialResolver> =
        Arc::new(AssetCredentialResolver::with_backend(store.clone()));
    let observations = Arc::new(Mutex::new(Vec::new()));
    let inner = FakeProvider::new(1, true, true, true).with_page(page(
        vec![entry("a.wav", "loc-a", EntryKind::Asset)],
        Coverage::Complete,
        None,
    ));
    let probe = CredentialProbeProvider::new(inner, resolver.clone(), observations.clone());
    let descriptor = ProviderDescriptor {
        id: probe.id(),
        kind: probe.kind(),
        display_name: "credential probe".to_string(),
    };
    let probe: Arc<dyn AssetProvider> = Arc::new(probe);
    let mut registry = ProviderRegistry::new();
    registry
        .register(descriptor, probe)
        .expect("register credential probe");

    let import_store =
        synvelis_library::ImportStore::new(import_dir.join("staging"), import_dir.join("media"));
    let blobs = synvelis_library::LocalBlobDir::new(import_store.blob_dir());
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".to_string()));
    app.set_credential_resolver(resolver);
    app.set_library_backend(LibraryBackend {
        registry: Arc::new(registry),
        principal: PrincipalId::new("test").expect("principal"),
        cache: None,
    });
    app.set_library_import(LibraryImportServices {
        store: import_store,
        blobs: Arc::new(blobs),
        publisher: Arc::new(synvelis_library::StagedBlobPublisher),
    });
    Fixture {
        app,
        root,
        project_dir,
        import_dir,
        store,
        observations,
    }
}

fn select_and_browse(app: &mut SynvelisApp, view: &str) {
    action(
        app,
        view,
        json!({ "action": "provider.select", "provider": PROVIDER_TAG }),
    );
    action(app, view, json!({ "action": "browse.refresh" }));
}

fn assert_secret_absent_in_tree(root: &Path) {
    if !root.exists() {
        return;
    }
    for entry in std::fs::read_dir(root).expect("read artifact dir") {
        let path = entry.expect("artifact entry").path();
        if path.is_dir() {
            assert_secret_absent_in_tree(&path);
        } else if path.is_file() {
            let bytes = std::fs::read(&path).expect("read artifact bytes");
            assert!(
                !bytes
                    .windows(SECRET.len())
                    .any(|window| window == SECRET.as_bytes()),
                "sentinel secret persisted in {}",
                path.display()
            );
        }
    }
}

fn assert_json_excludes_secret(value: &Value, artifact: &str) {
    let wire = serde_json::to_string(value).expect("artifact serializes");
    assert!(
        !wire.contains(SECRET),
        "sentinel secret persisted in {artifact}: {wire}"
    );
}

#[test]
fn resolver_success_is_uncached_and_debug_redacts_secret() {
    let store = Arc::new(MemoryCredentialStore::with_active_secret());
    let resolver = AssetCredentialResolver::with_backend(store.clone());
    let key = credential_key();
    let first = resolver.resolve(&key).expect("first resolve");
    let second = resolver.resolve(&key).expect("second resolve");
    assert_eq!(store.read_count(), 2, "resolver must not cache secrets");
    assert_eq!(first.context(), SECRET);
    assert_eq!(second.context(), SECRET);
    let debug = format!("{first:?}");
    assert!(debug.contains("<redacted>"));
    assert!(!debug.contains(SECRET));
}

#[test]
fn resolver_missing_revoked_and_store_unavailable_are_distinct() {
    let key = credential_key();

    let missing_store = Arc::new(MemoryCredentialStore::default());
    let missing = AssetCredentialResolver::with_backend(missing_store)
        .resolve(&key)
        .expect_err("missing credential");
    assert_eq!(missing.kind(), ProviderErrorKind::CredentialMissing);

    let revoked_store = Arc::new(MemoryCredentialStore::default());
    revoked_store.insert_enveloped(CredentialEntryState::Revoked, None, SECRET);
    let revoked = AssetCredentialResolver::with_backend(revoked_store)
        .resolve(&key)
        .expect_err("revoked credential");
    assert_eq!(revoked.kind(), ProviderErrorKind::AuthExpired);
    assert!(revoked.detail().contains("revoked"));
    assert!(!revoked.detail().contains(SECRET));

    let unavailable_store = Arc::new(MemoryCredentialStore::default());
    unavailable_store.set_failure(CredentialStoreFailure::Unavailable);
    let unavailable = AssetCredentialResolver::with_backend(unavailable_store)
        .resolve(&key)
        .expect_err("unavailable store");
    assert_eq!(
        unavailable.kind(),
        ProviderErrorKind::CredentialStoreUnavailable
    );
    assert!(!unavailable.detail().contains(SECRET));

    let unsupported_store = Arc::new(MemoryCredentialStore::default());
    unsupported_store.set_failure(CredentialStoreFailure::Unsupported);
    let unsupported = AssetCredentialResolver::with_backend(unsupported_store)
        .resolve(&key)
        .expect_err("unsupported store");
    assert_eq!(
        unsupported.kind(),
        ProviderErrorKind::CredentialStoreUnavailable
    );
    assert_eq!(unsupported.retry(), synvelis_library::RetryAdvice::Never);
}

#[test]
fn malformed_envelope_is_store_failure_without_secret_in_detail() {
    let store = Arc::new(MemoryCredentialStore::default());
    store.entries.lock().expect("entries lock").insert(
        KEY_TEXT.to_string(),
        format!("synvelis-credential/v1\nstate=active\nexpires-at=bad\n\n{SECRET}"),
    );
    let err = AssetCredentialResolver::with_backend(store)
        .resolve(&credential_key())
        .expect_err("malformed envelope");
    assert_eq!(err.kind(), ProviderErrorKind::CredentialStoreUnavailable);
    assert!(err.detail().contains(KEY_TEXT));
    assert!(!err.detail().contains(SECRET));
}

#[test]
fn same_resolver_reaches_sync_and_job_contexts_and_secret_is_not_persisted() {
    let mut fixture = credential_fixture("attach");
    fixture
        .app
        .project_new(&fixture.project_dir.to_string_lossy(), Some("p"))
        .expect("project_new");
    fixture.app.project_save().expect("project_save");
    fixture.app.project_reload().expect("project_reload");

    let view = open_view(&mut fixture.app);
    select_and_browse(&mut fixture.app, &view);
    action_json(
        &mut fixture.app,
        &view,
        json!({
            "action": "import.submit",
            "import_id": 41,
            "locator": "loc-a",
            "allow_full_object": true,
        }),
    );
    let finished = wait_job(&mut fixture.app, &import_key(41));
    assert_eq!(finished["terminal"]["kind"], "committed-live");
    fixture
        .app
        .project_save()
        .expect("project_save after import");

    let observations = fixture.observations.lock().expect("probe observations");
    let browse = observations
        .iter()
        .find(|observation| observation.operation == "browse")
        .expect("browse credential observation");
    assert!(browse.had_resolver);
    assert!(browse.same_resolver);
    assert!(browse.secret_matches);
    assert_eq!(browse.error_kind, None);
    let fetch = observations
        .iter()
        .find(|observation| observation.operation == "open_pinned")
        .expect("import fetch credential observation");
    assert!(fetch.had_resolver);
    assert!(fetch.same_resolver);
    assert!(fetch.secret_matches);
    assert_eq!(fetch.error_kind, None);
    drop(observations);

    assert_json_excludes_secret(&fixture.app.project_info(), "project info");
    assert_json_excludes_secret(&proj(&mut fixture.app, &view), "library view projection");
    assert_json_excludes_secret(&json!(jobs(&mut fixture.app)), "job ledger wire projection");
    assert_json_excludes_secret(
        &fixture
            .app
            .op_library_imports(&json!({}))
            .expect("library imports"),
        "library import projection",
    );
    assert_secret_absent_in_tree(&fixture.project_dir);
    assert_secret_absent_in_tree(&fixture.import_dir);

    let _ = std::fs::remove_dir_all(&fixture.root);
}

#[test]
fn job_ledger_surfaces_credential_missing_as_typed_reason() {
    let mut fixture = credential_fixture("typed-job");
    fixture
        .app
        .project_new(&fixture.project_dir.to_string_lossy(), Some("p"))
        .expect("project_new");
    let view = open_view(&mut fixture.app);
    select_and_browse(&mut fixture.app, &view);

    // Browse/select succeeded with the active credential. Remove the
    // entry only for the worker-time preview resolution, matching a
    // remote credential disappearing after catalog discovery.
    fixture.store.remove();
    action_json(
        &mut fixture.app,
        &view,
        json!({
            "action": "preview.fetch",
            "locator": "loc-a",
            "allow_full_object": true,
        }),
    );
    let finished = wait_job(&mut fixture.app, &preview_key(&view));
    assert_eq!(finished["terminal"]["kind"], "failed");
    assert_eq!(finished["terminal"]["reason"], "credential-missing");
    let detail = finished["terminal"]["detail"].as_str().expect("detail");
    assert!(detail.contains(KEY_TEXT));
    assert!(!detail.contains(SECRET));
    assert_json_excludes_secret(&json!(jobs(&mut fixture.app)), "failed job ledger");

    let observations = fixture.observations.lock().expect("probe observations");
    let preview = observations
        .iter()
        .find(|observation| observation.operation == "open_preview")
        .expect("preview credential observation");
    assert!(preview.had_resolver);
    assert!(preview.same_resolver);
    assert!(!preview.secret_matches);
    assert_eq!(
        preview.error_kind,
        Some(ProviderErrorKind::CredentialMissing)
    );

    let _ = std::fs::remove_dir_all(&fixture.root);
}

#[cfg(windows)]
#[test]
#[ignore = "writes and deletes one unique Windows Credential Manager entry"]
fn windows_credential_manager_roundtrip_opt_in() {
    let unique = format!(
        "sv781-os-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    );
    let key = CredentialKey::new(&unique).expect("unique key");
    let user = synvelis_app::credential_store_user(&key);
    let entry = keyring::Entry::new(synvelis_app::CREDENTIAL_STORE_SERVICE, &user)
        .expect("open Windows credential entry");
    let encoded = encode_credential_envelope(CredentialEntryState::Active, None, SECRET)
        .expect("encode OS test credential");

    let outcome = (|| {
        entry
            .set_password(&encoded)
            .map_err(|e| format!("set test credential: {e}"))?;
        let resolved = synvelis_app::AssetCredentialResolver::system()
            .resolve(&key)
            .map_err(|e| format!("resolve test credential: {e}"))?;
        (resolved.context() == SECRET)
            .then_some(())
            .ok_or_else(|| "resolved context differed from provisioned sentinel".to_string())
    })();
    let cleanup = entry.delete_credential();
    if let Err(e) = cleanup {
        panic!("Windows credential test entry cleanup failed: {e}; outcome={outcome:?}");
    }
    outcome.expect("Windows credential roundtrip");
}

//! ALIB-CACHE-UX-1 catalog-cache consumer wiring tests (synvelis#89).
//!
//! Drives `syn.library.*` ops against a [`FakeProvider`] bound
//! *through* a real [`LibraryCache`] — the same composition
//! `synvelis-native` builds from `SYNVELIS_LIBRARY_CACHE_DIR`.
//! Provider call counters are the oracle: a cache hit must not reach
//! the provider, `browse.refresh` must re-walk inside the TTL, and
//! offline/transient/denied refreshes must surface the cache's typed
//! coverage/fault contract — never a fabricated provider fault.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::library::*;
use ruviform_ui::BackendReport;
use ruviform_ui::dock::ViewInstanceId;
use serde_json::{Value, json};

use synvelis_app::SynvelisApp;
use synvelis_library::{
    AssetProvider, CachePolicy, Coverage, CredentialKey, CredentialResolver, EntryKind,
    LibraryCache, OpaqueCredential, ProviderDescriptor, ProviderError, ProviderErrorKind,
    ProviderId, ProviderRegistry,
};
use synvelis_workspace::LibraryBackend;

/// TTL long enough that no test outruns it — fresh hits stay fresh.
fn fresh_policy() -> CachePolicy {
    CachePolicy {
        catalog_ttl: Duration::from_secs(3600),
        ..CachePolicy::default()
    }
}

/// Re-open the same persisted index under a zero TTL: the open-time
/// scan recomputes expiry from the commit timestamp. Keep the same
/// model and provider so refresh still exercises the live view.
fn expire_catalog(app: &mut SynvelisApp, view: &str, fresh: &LibraryCache) -> Arc<LibraryCache> {
    assert_eq!(fresh.stats().catalog_entries, 1);
    assert_eq!(fresh.stats().expired_entries, 0);
    let policy = CachePolicy {
        catalog_ttl: Duration::ZERO,
        ..fresh_policy()
    };
    let aged = Arc::new(LibraryCache::open(fresh.root(), policy).expect("reopen catalog"));
    assert_eq!(aged.stats().catalog_entries, 1);
    assert_eq!(aged.stats().expired_entries, 1);
    let id = view
        .strip_prefix("view-")
        .and_then(|n| n.parse::<u64>().ok())
        .and_then(ViewInstanceId::new)
        .expect("view id parses");
    app.workspace_mut()
        .library_mut()
        .model_mut(id)
        .expect("selected library view")
        .set_cache(Some(Arc::clone(&aged)));
    aged
}

fn select_and_browse(app: &mut SynvelisApp, view: &str) {
    action(
        app,
        view,
        json!({ "action": "provider.select", "provider": PROVIDER_TAG }),
    );
    action(app, view, json!({ "action": "browse.refresh" }));
}

fn fault_reason(v: &Value) -> Option<String> {
    v["state"]["fault"]["reason"].as_str().map(str::to_string)
}

fn coverage(v: &Value) -> Option<String> {
    v["state"]["coverage"].as_str().map(str::to_string)
}

fn entry_count(v: &Value) -> usize {
    v["state"]["entries"].as_array().map_or(0, Vec::len)
}

/// A credential resolver that never resolves — the cache lane only
/// needs *a* resolver object; `FakeProvider` never asks for secrets.
struct StubResolver;

impl CredentialResolver for StubResolver {
    fn resolve(&self, key: &CredentialKey) -> Result<OpaqueCredential, ProviderError> {
        Err(ProviderError::new(
            ProviderErrorKind::CredentialMissing,
            format!("no credential for {key:?}"),
        ))
    }
}

/// Two browse pages: 65 entries then 1 — the walked index holds 66,
/// so the view's 64-entry page leaves a cache cursor to continue.
fn two_page_provider() -> Arc<FakeProvider> {
    let first: Vec<_> = (0..65)
        .map(|i| {
            entry(
                &format!("f{i:02}.wav"),
                &format!("loc/f{i:02}"),
                EntryKind::Asset,
            )
        })
        .collect();
    Arc::new(
        FakeProvider::new(1, true, true, true)
            .with_page(page(first, Coverage::Complete, Some("1")))
            .with_page(page(
                vec![entry("tail.wav", "loc/tail", EntryKind::Asset)],
                Coverage::Complete,
                None,
            )),
    )
}

#[test]
fn fresh_hit_serves_index_without_provider_walk() {
    let provider = Arc::new(
        FakeProvider::new(1, true, true, true)
            .with_page(page(
                vec![entry("a.wav", "loc-a", EntryKind::Asset)],
                Coverage::Complete,
                None,
            ))
            .with_search_page(page(
                vec![entry("s.wav", "loc-s", EntryKind::Asset)],
                Coverage::Complete,
                None,
            )),
    );
    let (mut app, cache, dir) = app_with_cache("fresh", provider.clone(), fresh_policy());
    let view = open_view(&mut app);
    select_and_browse(&mut app, &view);
    assert_eq!(provider.browse_calls(), 1, "initial refresh walks once");
    assert_eq!(
        coverage(&proj(&mut app, &view)).as_deref(),
        Some("complete")
    );

    // Repeating the same search is a Normal-mode fresh hit.
    action(
        &mut app,
        &view,
        json!({ "action": "search.set", "text": "a" }),
    );
    assert_eq!(provider.search_calls(), 1);
    action(
        &mut app,
        &view,
        json!({ "action": "search.set", "text": "a" }),
    );
    assert_eq!(provider.search_calls(), 1, "repeat search must not re-walk");

    // `search.clear` re-lists browse in Normal mode — the TTL-fresh
    // root index serves without a provider call (paging/back-and-forth
    // never re-scans, the parent spec's AL-R-13 contract).
    action(&mut app, &view, json!({ "action": "search.clear" }));
    assert_eq!(provider.browse_calls(), 1, "browse fresh hit — no re-scan");
    assert_eq!(entry_count(&proj(&mut app, &view)), 1);
    assert_eq!(cache.stats().catalog_entries, 2, "browse + search indexes");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn forced_refresh_rewalks_within_ttl() {
    let provider = Arc::new(
        FakeProvider::new(1, true, true, true)
            .with_page(page(
                vec![entry("a.wav", "loc-a", EntryKind::Asset)],
                Coverage::Complete,
                None,
            ))
            .with_search_page(page(
                vec![entry("s.wav", "loc-s", EntryKind::Asset)],
                Coverage::Complete,
                None,
            )),
    );
    let (mut app, _cache, dir) = app_with_cache("refresh", provider.clone(), fresh_policy());
    let view = open_view(&mut app);
    select_and_browse(&mut app, &view);
    assert_eq!(provider.browse_calls(), 1);

    // `browse.refresh` keeps its meaning under the cache: explicit
    // revalidation bypasses the fresh hit and re-walks the provider.
    action(&mut app, &view, json!({ "action": "browse.refresh" }));
    assert_eq!(
        provider.browse_calls(),
        2,
        "refresh must re-walk within TTL"
    );
    assert_eq!(entry_count(&proj(&mut app, &view)), 1);
    assert_eq!(
        coverage(&proj(&mut app, &view)).as_deref(),
        Some("complete")
    );

    // Refresh during an active search revalidates the *search* index.
    action(
        &mut app,
        &view,
        json!({ "action": "search.set", "text": "a" }),
    );
    assert_eq!(provider.search_calls(), 1);
    action(&mut app, &view, json!({ "action": "browse.refresh" }));
    assert_eq!(
        provider.search_calls(),
        2,
        "refresh re-walks the search query"
    );
    assert_eq!(provider.browse_calls(), 2, "no browse walk while searching");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cursor_continuation_serves_from_index_without_provider_walk() {
    let provider = two_page_provider();
    let (mut app, _cache, dir) = app_with_cache("cursor", provider.clone(), fresh_policy());
    let view = open_view(&mut app);
    select_and_browse(&mut app, &view);
    // The walk consumed both provider pages building the index; the
    // view page holds the first 64 of 66 entries plus a cache cursor.
    assert_eq!(provider.browse_calls(), 2);
    let v = proj(&mut app, &view);
    assert_eq!(entry_count(&v), 64);
    assert!(v["state"]["next_cursor"].is_string());

    action(&mut app, &view, json!({ "action": "browse.more" }));
    let v = proj(&mut app, &view);
    assert_eq!(entry_count(&v), 66, "cursor page appends from the index");
    assert_eq!(
        provider.browse_calls(),
        2,
        "cursor continuation never re-walks"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn offline_refresh_serves_offline_cached_snapshot() {
    let provider = Arc::new(FakeProvider::new(1, true, true, true).with_page(page(
        vec![entry("a.wav", "loc-a", EntryKind::Asset)],
        Coverage::Complete,
        None,
    )));
    let (mut app, cache, dir) = app_with_cache("offline", provider.clone(), fresh_policy());
    let view = open_view(&mut app);
    select_and_browse(&mut app, &view);
    assert_eq!(
        coverage(&proj(&mut app, &view)).as_deref(),
        Some("complete")
    );

    let cache = expire_catalog(&mut app, &view, &cache);
    provider.set_browse_error(Some(ProviderErrorKind::Offline));
    action(&mut app, &view, json!({ "action": "browse.refresh" }));

    let v = proj(&mut app, &view);
    assert_eq!(provider.browse_calls(), 2, "refresh attempted the walk");
    assert_eq!(
        coverage(&v).as_deref(),
        Some("offline-cached"),
        "offline refresh serves the aged snapshot honestly"
    );
    assert_eq!(entry_count(&v), 1, "snapshot entries still listed");
    assert!(
        fault_reason(&v).is_none(),
        "offline fallback is not a fault"
    );
    assert_eq!(cache.stats().catalog_entries, 1, "snapshot retained");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn transient_refresh_serves_stale_snapshot() {
    let provider = Arc::new(FakeProvider::new(1, true, true, true).with_page(page(
        vec![entry("a.wav", "loc-a", EntryKind::Asset)],
        Coverage::Complete,
        None,
    )));
    let (mut app, cache, dir) = app_with_cache("stale", provider.clone(), fresh_policy());
    let view = open_view(&mut app);
    select_and_browse(&mut app, &view);
    assert_eq!(
        coverage(&proj(&mut app, &view)).as_deref(),
        Some("complete")
    );

    let cache = expire_catalog(&mut app, &view, &cache);
    provider.set_browse_error(Some(ProviderErrorKind::TransientIo));
    action(&mut app, &view, json!({ "action": "browse.refresh" }));

    let v = proj(&mut app, &view);
    assert_eq!(provider.browse_calls(), 2);
    assert_eq!(
        coverage(&v).as_deref(),
        Some("stale"),
        "transient refresh serves the aged snapshot as stale"
    );
    assert_eq!(entry_count(&v), 1);
    assert!(fault_reason(&v).is_none());

    assert_eq!(cache.stats().catalog_entries, 1, "snapshot retained");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn denied_refresh_is_typed_fault_and_retires_index() {
    let provider = Arc::new(FakeProvider::new(1, true, true, true).with_page(page(
        vec![entry("a.wav", "loc-a", EntryKind::Asset)],
        Coverage::Complete,
        None,
    )));
    let (mut app, cache, dir) = app_with_cache("denied", provider.clone(), fresh_policy());
    let view = open_view(&mut app);
    select_and_browse(&mut app, &view);
    assert_eq!(provider.browse_calls(), 1);

    // PermissionDenied/AuthExpired never collapse into the
    // offline/stale snapshot lanes — they surface as their own typed
    // faults and retire the principal's cached entries.
    provider.set_browse_error(Some(ProviderErrorKind::PermissionDenied));
    action(&mut app, &view, json!({ "action": "browse.refresh" }));
    let v = proj(&mut app, &view);
    assert_eq!(provider.browse_calls(), 2);
    assert_eq!(fault_reason(&v).as_deref(), Some("permission-denied"));
    assert_eq!(cache.stats().catalog_entries, 0, "denial retires the index");

    provider.set_browse_error(Some(ProviderErrorKind::AuthExpired));
    action(&mut app, &view, json!({ "action": "browse.refresh" }));
    let v = proj(&mut app, &view);
    assert_eq!(provider.browse_calls(), 3);
    assert_eq!(fault_reason(&v).as_deref(), Some("auth-expired"));
    assert_eq!(cache.stats().catalog_entries, 0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn uncached_backend_preserves_direct_browse() {
    // `cache: None` — the pre-ALIB-CACHE-UX-1 path: every listing
    // gesture reaches the provider, coverage passes through verbatim.
    let provider = Arc::new(FakeProvider::new(1, true, true, true).with_page(page(
        vec![entry("a.wav", "loc-a", EntryKind::Asset)],
        Coverage::Complete,
        None,
    )));
    let mut registry = ProviderRegistry::new();
    registry
        .register(
            ProviderDescriptor {
                id: provider.id(),
                kind: provider.kind(),
                display_name: "fake".to_string(),
            },
            provider.clone(),
        )
        .expect("register");
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".to_string()));
    app.set_library_backend(LibraryBackend {
        registry: Arc::new(registry),
        principal: synvelis_library::PrincipalId::new("test").unwrap(),
        cache: None,
    });
    let view = open_view(&mut app);
    select_and_browse(&mut app, &view);
    assert_eq!(provider.browse_calls(), 1);

    action(&mut app, &view, json!({ "action": "search.clear" }));
    assert_eq!(provider.browse_calls(), 2, "no cache — every list walks");
    action(&mut app, &view, json!({ "action": "browse.refresh" }));
    assert_eq!(provider.browse_calls(), 3);
}

#[test]
fn provider_switch_isolates_cache_keys() {
    // The cache key binds provider id — switching connections never
    // serves another root's index (the consumer-level half of the
    // "root change → cache key change" contract; `provider_id_for_root`
    // unit tests cover env-root → id derivation).
    let p1 = Arc::new(FakeProvider::new(1, true, true, true).with_page(page(
        vec![entry("a.wav", "loc-a", EntryKind::Asset)],
        Coverage::Complete,
        None,
    )));
    let p2 = Arc::new(FakeProvider::new(2, true, true, true).with_page(page(
        vec![entry("b.wav", "loc-b", EntryKind::Asset)],
        Coverage::Complete,
        None,
    )));
    let dir = synvelis_test_support::test_tmp_dir().join(format!(
        "sv89-libcache-switch-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let cache =
        Arc::new(LibraryCache::open(dir.join("cache"), fresh_policy()).expect("open cache"));
    let mut registry = ProviderRegistry::new();
    for provider in [&p1, &p2] {
        registry
            .register(
                ProviderDescriptor {
                    id: provider.id(),
                    kind: provider.kind(),
                    display_name: "fake".to_string(),
                },
                provider.clone(),
            )
            .expect("register");
    }
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".to_string()));
    app.set_library_backend(LibraryBackend {
        registry: Arc::new(registry),
        principal: synvelis_library::PrincipalId::new("test").unwrap(),
        cache: Some(cache),
    });
    let view = open_view(&mut app);
    let tag1 = ProviderId::new(1).to_tagged();
    let tag2 = ProviderId::new(2).to_tagged();

    action(
        &mut app,
        &view,
        json!({ "action": "provider.select", "provider": tag1 }),
    );
    action(&mut app, &view, json!({ "action": "browse.refresh" }));
    assert_eq!(p1.browse_calls(), 1);
    action(
        &mut app,
        &view,
        json!({ "action": "provider.select", "provider": tag2 }),
    );
    action(&mut app, &view, json!({ "action": "browse.refresh" }));
    assert_eq!(p2.browse_calls(), 1);

    // Back on provider 1, a Normal-mode list hits *its* index — the
    // provider-2 walk neither populated nor evicted it.
    action(
        &mut app,
        &view,
        json!({ "action": "provider.select", "provider": tag1 }),
    );
    action(&mut app, &view, json!({ "action": "search.clear" }));
    assert_eq!(p1.browse_calls(), 1, "provider-1 index still fresh");
    assert_eq!(p2.browse_calls(), 1);
    let v = proj(&mut app, &view);
    assert_eq!(entry_count(&v), 1);
    assert_eq!(v["state"]["entries"][0]["locator"], "loc-a");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn credential_replacement_retires_principal_catalog() {
    let provider = Arc::new(
        FakeProvider::new(1, true, true, true)
            .with_page(page(
                vec![entry("a.wav", "loc-a", EntryKind::Asset)],
                Coverage::Complete,
                None,
            ))
            .with_search_page(page(
                vec![entry("s.wav", "loc-s", EntryKind::Asset)],
                Coverage::Complete,
                None,
            )),
    );
    let (mut app, cache, dir) = app_with_cache("creds", provider.clone(), fresh_policy());
    let view = open_view(&mut app);
    select_and_browse(&mut app, &view);
    action(
        &mut app,
        &view,
        json!({ "action": "search.set", "text": "a" }),
    );
    assert_eq!(provider.browse_calls(), 1);
    assert_eq!(provider.search_calls(), 1);
    assert_eq!(cache.stats().catalog_entries, 2);

    // Replacing the resolver conservatively retires the principal:
    // epoch bump + entry removal — the next Normal fetches re-walk
    // instead of serving data fetched under the old credentials.
    app.set_credential_resolver(Arc::new(StubResolver));
    assert_eq!(
        cache.stats().catalog_entries,
        0,
        "resolver swap retires entries"
    );

    action(&mut app, &view, json!({ "action": "search.clear" }));
    assert_eq!(provider.browse_calls(), 2, "retired browse index re-walks");
    action(
        &mut app,
        &view,
        json!({ "action": "search.set", "text": "a" }),
    );
    assert_eq!(provider.search_calls(), 2, "retired search index re-walks");
    assert_eq!(cache.stats().catalog_entries, 2);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn project_reload_rebind_keeps_cache_handle() {
    // `project.new` replaces the whole WorkspaceManager — the
    // retained backend (and its `Arc<LibraryCache>`) must rebind so
    // post-reload lists still hit the same index.
    let provider = Arc::new(FakeProvider::new(1, true, true, true).with_page(page(
        vec![entry("a.wav", "loc-a", EntryKind::Asset)],
        Coverage::Complete,
        None,
    )));
    let (mut app, cache, dir) = app_with_cache("rebind", provider.clone(), fresh_policy());
    let view = open_view(&mut app);
    select_and_browse(&mut app, &view);
    assert_eq!(provider.browse_calls(), 1);

    let bundle = dir.join("project");
    app.project_new(&bundle.to_string_lossy(), Some("rebind"))
        .expect("project.new");

    // Fresh workspace → fresh view → re-select + Normal-mode list.
    let view2 = open_view(&mut app);
    action(
        &mut app,
        &view2,
        json!({ "action": "provider.select", "provider": PROVIDER_TAG }),
    );
    action(&mut app, &view2, json!({ "action": "search.clear" }));
    assert_eq!(
        provider.browse_calls(),
        1,
        "rebuilt view still hits the surviving cache index"
    );
    let v = proj(&mut app, &view2);
    assert_eq!(entry_count(&v), 1);
    assert_eq!(cache.stats().catalog_entries, 1);

    let _ = std::fs::remove_dir_all(&dir);
}

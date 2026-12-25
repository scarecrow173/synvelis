//! Real loopback `WebDAV` + actual disk catalog cache. An explicit
//! re-observation failure cannot be hidden by a still-fresh TTL.
use super::*;
use synvelis_library::{
    CacheError, CachePolicy, CatalogFetchMode, CatalogGeneration, LibraryCache,
};

fn cache(tree: &TempTree) -> LibraryCache {
    LibraryCache::open(
        tree.join("catalog-cache"),
        CachePolicy {
            catalog_ttl: Duration::from_hours(1),
            ..CachePolicy::default()
        },
    )
    .expect("real cache")
}

fn assert_fresh_pinned_continuation(
    cache: &LibraryCache,
    p: &WebDavProvider,
    generation: CatalogGeneration,
    cx: &ProviderContext,
) {
    let mut cursor_req = scope_req(None, 1);
    let first = cache
        .browse(p, &cursor_req, generation, cx)
        .expect("fresh cached page");
    assert_eq!(first.coverage, Coverage::Partial);
    cursor_req.cursor = first.next_cursor;
    let next = cache
        .browse_with_mode(
            p,
            &cursor_req,
            generation,
            CatalogFetchMode::ForceRefresh,
            cx,
        )
        .expect("pinned continuation");
    assert_eq!(next.coverage, Coverage::Complete);
    assert_eq!(names(&next), ["b.wav"]);
}

#[test]
fn forced_refresh_reveals_actual_webdav_transient_within_ttl_and_recovers() {
    // Control only the ordinary server response. Requests are actual
    // HTTP PROPFIND via the production provider and real cache files.
    let state = Arc::new(Mutex::new((207_u16, 0_usize, false)));
    let handler = Arc::clone(&state);
    let server = MockServer::start(Arc::new(move |req| {
        assert_eq!(req.method, "PROPFIND");
        assert_eq!(req.header("depth"), Some("1"));
        let mut current = handler.lock().unwrap();
        current.1 += 1;
        if current.0 != 207 {
            return current.0.into();
        }
        if current.2 {
            return propfind_response(
                "/",
                &[
                    ("/", dir_props()),
                    ("/recovered.wav", &file_props(44, Some("\"v2\""))),
                ],
            );
        }
        propfind_response(
            "/",
            &[
                ("/", dir_props()),
                ("/a.wav", &file_props(11, Some("\"v1a\""))),
                ("/b.wav", &file_props(22, Some("\"v1b\""))),
            ],
        )
    }));
    let p = provider(&server);
    let tree = TempTree::new("webdav-forced-fallback");
    let cache = cache(&tree);
    let cx = cx();
    let generation = CatalogGeneration(7);
    let req = scope_req(None, 10);
    let initial = cache
        .browse(&p, &req, generation, &cx)
        .expect("complete actual listing");
    assert_eq!(names(&initial), ["a.wav", "b.wav"]);
    assert_eq!(initial.coverage, Coverage::Complete);
    let hits = state.lock().unwrap().1;
    assert_fresh_pinned_continuation(&cache, &p, generation, &cx);
    assert_eq!(
        state.lock().unwrap().1,
        hits,
        "fresh hit and pinned cursor never re-walk"
    );

    // No sleep/expiry: explicit provider failures during a one-hour
    // TTL must be represented independently of snapshot freshness.
    let mut outcomes = Vec::new();
    for status in [503_u16, 429] {
        let before = {
            let mut current = state.lock().unwrap();
            current.0 = status;
            current.1
        };
        let fallback = cache
            .browse_with_mode(&p, &req, generation, CatalogFetchMode::ForceRefresh, &cx)
            .expect("actual provider failure has prior cached snapshot");
        assert!(
            state.lock().unwrap().1 > before,
            "forced refresh reached actual server"
        );
        assert_eq!(fallback.entries, initial.entries);
        assert_eq!(fallback.observed_at, initial.observed_at);
        assert_eq!(cache.stats().catalog_entries, 1);
        outcomes.push(fallback.coverage);
    }
    // Normal cache hit still follows the existing TTL policy; a forced
    // refresh never invents a newer generation or discards the index.
    let before = state.lock().unwrap().1;
    let fresh = cache
        .browse(&p, &req, generation, &cx)
        .expect("ordinary TTL hit");
    assert_eq!(fresh.coverage, Coverage::Complete);
    assert_eq!(fresh.entries, initial.entries);
    assert_eq!(state.lock().unwrap().1, before);
    {
        let mut current = state.lock().unwrap();
        current.0 = 207;
        current.2 = true;
    }
    let recovered = cache
        .browse_with_mode(&p, &req, generation, CatalogFetchMode::ForceRefresh, &cx)
        .expect("provider restored");
    assert_eq!(recovered.coverage, Coverage::Complete);
    assert_eq!(names(&recovered), ["recovered.wav"]);
    assert_eq!(cache.stats().catalog_entries, 1);
    // A real authorization denial is not a transient cache fallback.
    state.lock().unwrap().0 = 401;
    let denied = cache
        .browse_with_mode(&p, &req, generation, CatalogFetchMode::ForceRefresh, &cx)
        .expect_err("auth denial retires principal");
    assert!(
        matches!(denied, CacheError::Provider(error) if error.kind() == ProviderErrorKind::AuthExpired)
    );
    assert_eq!(cache.stats().catalog_entries, 0);
    // Assert last so the baseline supplies both independent actual
    // response outcomes, not merely the first failing assertion.
    assert_eq!(outcomes, [Coverage::Stale, Coverage::Stale]);
}

#[test]
fn forced_refresh_reveals_actual_webdav_offline_within_ttl_without_generation_change() {
    let server = MockServer::start(Arc::new(|_| {
        propfind_response(
            "/",
            &[
                ("/", dir_props()),
                ("/held.wav", &file_props(8, Some("\"v1\""))),
            ],
        )
    }));
    let p = provider(&server);
    let tree = TempTree::new("webdav-forced-offline");
    let cache = cache(&tree);
    let cx = cx();
    let generation = CatalogGeneration(19);
    let req = scope_req(None, 10);
    let initial = cache
        .browse(&p, &req, generation, &cx)
        .expect("actual listing");
    assert_eq!(initial.coverage, Coverage::Complete);
    assert_eq!(names(&initial), ["held.wav"]);
    drop(server);
    let error = p.browse(&req, &cx).expect_err("real listener was stopped");
    assert_eq!(error.kind(), ProviderErrorKind::Offline);
    let cached = cache
        .browse_with_mode(&p, &req, generation, CatalogFetchMode::ForceRefresh, &cx)
        .expect("same index retained after offline forced refresh");
    assert_eq!(cached.entries, initial.entries);
    assert_eq!(cached.observed_at, initial.observed_at);
    assert_eq!(cache.stats().catalog_entries, 1);
    assert_eq!(cached.coverage, Coverage::OfflineCached);
}

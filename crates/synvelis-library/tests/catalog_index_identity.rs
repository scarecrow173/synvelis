//! Ordinary catalog publication interruption and pinned cursor identity.
//! Both payloads are produced through real `WebDAV` and the real cache,
//! then the next valid payload alone is observed under the old sidecar.
mod common;

use common::webdav_fixture::{MockServer, dir_props, file_props, propfind_response};
use common::{TempTree, cx, pid};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};
use synvelis_library::{
    AssetProvider, BrowsePage, BrowseRequest, BrowseScope, CacheError, CachePolicy,
    CatalogFetchMode, CatalogGeneration, Coverage, FilterSpec, LibraryCache, OpaquePageCursor,
    ProviderErrorKind, SortSpec, WebDavConfig, WebDavProvider, WebDavUrl,
};

const GENERATION: CatalogGeneration = CatalogGeneration(13);

struct Pause {
    entered: mpsc::Sender<()>,
    release: mpsc::Receiver<()>,
}

struct ServerState {
    status: u16,
    next_listing: bool,
    hits: usize,
    pause: Option<Pause>,
}

struct Pair {
    _tree: TempTree,
    _server: MockServer,
    state: Arc<Mutex<ServerState>>,
    provider: Arc<WebDavProvider>,
    cache_root: PathBuf,
    cache: Option<Arc<LibraryCache>>,
    slot: PathBuf,
    old_meta: Vec<u8>,
    old_cursor: OpaquePageCursor,
    next_payload: Vec<u8>,
}

fn policy() -> CachePolicy {
    CachePolicy {
        catalog_ttl: Duration::from_secs(3600),
        ..CachePolicy::default()
    }
}

fn request(limit: u32, cursor: Option<OpaquePageCursor>) -> BrowseRequest {
    BrowseRequest {
        scope: BrowseScope::Root,
        page_limit: limit,
        cursor,
        sort: SortSpec::default(),
        filter: FilterSpec::default(),
    }
}

fn names(page: &BrowsePage) -> Vec<String> {
    page.entries
        .iter()
        .map(|e| e.display_name.clone())
        .collect()
}

fn sole_child(path: &Path) -> PathBuf {
    let mut children = fs::read_dir(path).unwrap();
    let only = children.next().unwrap().unwrap().path();
    assert!(children.next().is_none(), "exactly one cache namespace");
    only
}

fn slot(root: &Path) -> PathBuf {
    sole_child(&sole_child(&root.join("catalog")))
}

impl Pair {
    fn new(tag: &str) -> Self {
        let state = Arc::new(Mutex::new(ServerState {
            status: 207,
            next_listing: false,
            hits: 0,
            pause: None,
        }));
        let handler = Arc::clone(&state);
        let server = MockServer::start(Arc::new(move |req| {
            assert_eq!(req.method, "PROPFIND");
            let (status, next_listing, pause) = {
                let mut current = handler.lock().unwrap();
                current.hits += 1;
                (current.status, current.next_listing, current.pause.take())
            };
            if let Some(pause) = pause {
                pause.entered.send(()).unwrap();
                pause.release.recv_timeout(Duration::from_secs(10)).unwrap();
            }
            if status != 207 {
                return status.into();
            }
            if next_listing {
                propfind_response(
                    "/",
                    &[
                        ("/", dir_props()),
                        ("/c.wav", &file_props(33, Some("\"c2\""))),
                        ("/d.wav", &file_props(44, Some("\"d2\""))),
                    ],
                )
            } else {
                propfind_response(
                    "/",
                    &[
                        ("/", dir_props()),
                        ("/a.wav", &file_props(11, Some("\"a1\""))),
                        ("/b.wav", &file_props(22, Some("\"b1\""))),
                    ],
                )
            }
        }));
        let provider = Arc::new(
            WebDavProvider::new(
                pid(0x91_05),
                WebDavConfig {
                    url: WebDavUrl::parse(&server.url()).unwrap(),
                    root_path: "/".into(),
                    credential_key: None,
                },
            )
            .unwrap(),
        );
        let tree = TempTree::new(tag);
        let cache_root = tree.join("cache-old");
        let cache = Arc::new(LibraryCache::open(&cache_root, policy()).unwrap());
        let first = cache
            .browse(&*provider, &request(1, None), GENERATION, &cx())
            .unwrap();
        assert_eq!(names(&first), ["a.wav"]);
        assert_eq!(first.coverage, Coverage::Partial);
        let old_cursor = first.next_cursor.unwrap();
        let old_slot = slot(&cache_root);
        let old_payload = fs::read(old_slot.join("index.json")).unwrap();
        let old_meta = fs::read(old_slot.join("meta.json")).unwrap();

        // Produce the next valid payload via a separate actual cache
        // under exactly the same query/provider/principal/generation.
        state.lock().unwrap().next_listing = true;
        let next_root = tree.join("cache-next");
        let next = LibraryCache::open(&next_root, policy()).unwrap();
        let listed = next
            .browse(&*provider, &request(10, None), GENERATION, &cx())
            .unwrap();
        assert_eq!(names(&listed), ["c.wav", "d.wav"]);
        assert_eq!(listed.coverage, Coverage::Complete);
        let next_slot = slot(&next_root);
        assert_eq!(
            old_slot.file_name(),
            next_slot.file_name(),
            "same cache key"
        );
        assert_eq!(
            old_slot.parent().unwrap().file_name(),
            next_slot.parent().unwrap().file_name(),
            "same principal"
        );
        let next_payload = fs::read(next_slot.join("index.json")).unwrap();
        assert_ne!(old_payload, next_payload);
        assert_ne!(old_meta, fs::read(next_slot.join("meta.json")).unwrap());
        drop(next);
        Self {
            _tree: tree,
            _server: server,
            state,
            provider,
            cache_root,
            cache: Some(cache),
            slot: old_slot,
            old_meta,
            old_cursor,
            next_payload,
        }
    }

    fn cache(&self) -> &LibraryCache {
        self.cache.as_ref().unwrap()
    }

    fn install_next_payload_only(&self) {
        fs::write(self.slot.join("index.json"), &self.next_payload).unwrap();
        // An interrupted pair is composed of real successful
        // publication bytes, not malformed JSON or guessed cursor.
        assert_eq!(
            fs::read(self.slot.join("meta.json")).unwrap(),
            self.old_meta
        );
        assert_eq!(
            fs::read(self.slot.join("index.json")).unwrap(),
            self.next_payload
        );
    }

    fn reopen(&mut self) {
        drop(self.cache.take());
        self.cache = Some(Arc::new(
            LibraryCache::open(&self.cache_root, policy()).unwrap(),
        ));
    }

    fn old_page(&self) -> Result<BrowsePage, CacheError> {
        self.cache().browse(
            &*self.provider,
            &request(1, Some(self.old_cursor.clone())),
            GENERATION,
            &cx(),
        )
    }

    fn recover(&self) {
        self.state.lock().unwrap().status = 207;
        let next = self
            .cache()
            .browse_with_mode(
                &*self.provider,
                &request(1, None),
                GENERATION,
                CatalogFetchMode::ForceRefresh,
                &cx(),
            )
            .unwrap();
        assert_eq!(names(&next), ["c.wav"]);
        let tail = self
            .cache()
            .browse(
                &*self.provider,
                &request(1, next.next_cursor),
                GENERATION,
                &cx(),
            )
            .unwrap();
        assert_eq!(names(&tail), ["d.wav"]);
        assert_eq!(tail.coverage, Coverage::Complete);
        assert!(is_cursor_invalid(&self.old_page()));
    }
}

fn is_cursor_invalid(result: &Result<BrowsePage, CacheError>) -> bool {
    matches!(result, Err(CacheError::Provider(error)) if error.kind() == ProviderErrorKind::CursorInvalid)
}

#[test]
fn old_cursor_refuses_actual_next_payload_with_previous_meta_current_and_reopened() {
    let mut observations = Vec::new();
    for reopen in [false, true] {
        let mut f = Pair::new(&format!("catalog-pair-cursor-{reopen}"));
        f.install_next_payload_only();
        if reopen {
            f.reopen();
        }
        let result = f.old_page();
        observations.push((reopen, is_cursor_invalid(&result), format!("{result:?}")));
        f.recover();
    }
    assert!(
        observations.iter().all(|(_, invalid, _)| *invalid),
        "old cursor accepted different valid index: {observations:?}"
    );
}

#[test]
fn ordinary_fresh_query_cannot_serve_interrupted_actual_payload_as_cached_complete() {
    let f = Pair::new("catalog-pair-ordinary");
    f.install_next_payload_only();
    f.state.lock().unwrap().status = 503;
    let before = f.state.lock().unwrap().hits;
    let result = f
        .cache()
        .browse(&*f.provider, &request(10, None), GENERATION, &cx());
    let after = f.state.lock().unwrap().hits;
    f.recover();
    assert!(
        after > before,
        "invalid cached pair must re-observe, not return old-meta fresh hit: {result:?}"
    );
    assert!(
        matches!(result, Err(CacheError::Provider(error)) if error.kind() == ProviderErrorKind::TransientIo)
    );
}

#[test]
fn old_cursor_refusal_during_real_refresh_does_not_delete_valid_next_publication() {
    let f = Pair::new("catalog-pair-flight");
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    f.state.lock().unwrap().pause = Some(Pause {
        entered: entered_tx,
        release: release_rx,
    });
    let cache = Arc::clone(f.cache.as_ref().unwrap());
    let provider = Arc::clone(&f.provider);
    let worker = thread::spawn(move || {
        cache.browse_with_mode(
            &*provider,
            &request(1, None),
            GENERATION,
            CatalogFetchMode::ForceRefresh,
            &cx(),
        )
    });
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    f.install_next_payload_only();
    let old = f.old_page();
    let preserved = fs::read(f.slot.join("index.json")).is_ok_and(|bytes| bytes == f.next_payload);
    // Always release the actual fixture worker before any assertion.
    release_tx.send(()).unwrap();
    let rebuilt = worker.join().unwrap().expect("actual refresh completed");
    assert!(
        is_cursor_invalid(&old),
        "old cursor accepted different payload: {old:?}"
    );
    assert!(
        preserved,
        "reader destroyed valid next payload during active refresh"
    );
    assert_eq!(names(&rebuilt), ["c.wav"]);
    let tail = f
        .cache()
        .browse(
            &*f.provider,
            &request(1, rebuilt.next_cursor),
            GENERATION,
            &cx(),
        )
        .unwrap();
    assert_eq!(names(&tail), ["d.wav"]);
    assert_eq!(tail.coverage, Coverage::Complete);
    assert!(is_cursor_invalid(&f.old_page()));
}

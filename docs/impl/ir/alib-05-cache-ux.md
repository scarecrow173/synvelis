---
id: "IMPL-Sv89Alib05CacheUx01"
type: "impl"
status: "in-progress"
title: "ALIB-CACHE-UX-1 — Browser/Import UX の catalog browse/search を LibraryCache 経由にする consumer wiring（synvelis#89、ALIB-03 handoff）"
created: "2026-12-13"
updated: "2026-12-13"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/89"
    - "https://github.com/scarecrow173/synvelis/issues/87"
    - "https://github.com/scarecrow173/synvelis/issues/9"
  changes:
    added:
      - type: "file"
        path: "docs/impl/ir/alib-05-cache-ux.md"
      - type: "file"
        path: "crates/synvelis-app/src/library_provider.rs"
      - type: "file"
        path: "crates/synvelis-app/tests/library_cache.rs"
    modified:
      - type: "file"
        path: "crates/synvelis-library/src/catalog.rs"
      - type: "file"
        path: "crates/synvelis-library/src/lib.rs"
      - type: "file"
        path: "crates/synvelis-library/tests/cache.rs"
      - type: "file"
        path: "crates/synvelis-workspace/src/library_ui.rs"
      - type: "file"
        path: "crates/synvelis-app/src/app.rs"
      - type: "file"
        path: "crates/synvelis-app/src/bin/synvelis-native.rs"
      - type: "file"
        path: "crates/synvelis-app/src/lib.rs"
      - type: "file"
        path: "crates/synvelis-app/tests/common/library.rs"
      - type: "file"
        path: "crates/synvelis-app/tests/credential_resolver.rs"
      - type: "file"
        path: "crates/synvelis-app/tests/library_browser.rs"
      - type: "file"
        path: "crates/synvelis-app/tests/sv643_jobs_ledger.rs"
      - type: "file"
        path: "crates/synvelis-app/tests/sv646_pending_commit_replay.rs"
      - type: "file"
        path: "docs/test-specs/alib-05-browser-import-ux.md"
      - type: "file"
        path: "docs/evidence/asset-library.md"
      - type: "file"
        path: "evidence/sv89/verification.md"
      - type: "file"
        path: "evidence/sv89/acceptance-ledger.md"
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements:
    - "docs/specs/alib-03-catalog-preview-cache.md"
    - "docs/specs/asset-library.md"
  implemented-by: []
  depends-on:
    - "docs/specs/alib-03-catalog-preview-cache.md"
    - "docs/impl/ir/alib-05-native-mount.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/test-specs/alib-05-browser-import-ux.md"
    - "docs/test-specs/alib-03-catalog-preview-cache.md"
    - "evidence/sv89/verification.md"
    - "evidence/sv89/acceptance-ledger.md"
  refines:
    - "docs/impl/ir/alib-05-native-mount.md"
  refined-by: []
  derives-from:
    - "docs/designs/alib-03-catalog-preview-cache-design.md"
    - "docs/designs/asset-library-design.md"
  derived-by: []
  verifies: []
  verified-by:
    - "crates/synvelis-library/tests/cache.rs"
    - "crates/synvelis-workspace/src/library_ui.rs"
    - "crates/synvelis-app/tests/library_cache.rs"
    - "crates/synvelis-app/src/library_provider.rs"
  references:
    - "evidence/sv89/verification.md"
    - "evidence/sv89/acceptance-ledger.md"
  defers:
    - "https://github.com/scarecrow173/synvelis/issues/114"
    - "https://github.com/scarecrow173/synvelis/issues/91"
    - "https://github.com/scarecrow173/synvelis/issues/86"
  deferred-by: []
---

# ALIB-CACHE-UX-1 — catalog browse/search の `LibraryCache` consumer wiring（synvelis#89）

## Summary

ALIB-03（synvelis#87）で実装済みの `LibraryCache` を
Browser/Import UX の catalog browse/search 経路へ接続する
slice。cache はこれまで `synvelis-library` の tests でしか
使われず、`synvelis-workspace` は browse/search を provider
へ直接呼んでいたため、親仕様 `docs/specs/asset-library.md`
の「paging/往復で再スキャンしない」「offline/stale の最後の
索引表示」を製品経路で満たせていなかった。#87 の引渡し契約
（coverage/principal 世代/cancel/byte budget を表示側が
そのまま消費する Owner）に従い、本 slice で consumer
wiring を実装する。

## Context

`LibraryCache`（`crates/synvelis-library/src/cache.rs`）は
catalog index・TTL・principal/credential 世代・aged
snapshot fallback・byte budget を既に所有していたが、
`LibraryBackend`/`LibraryViewModel`（`crates/
synvelis-workspace/src/library_ui.rs`）は `browse`/`search`
を provider へ直接 dispatch しており、cache の fresh-hit・
`OfflineCached`/`Stale` coverage・credential retire が
製品経路に届いていなかった。また `synvelis-native` の
composition は固定 `ProviderId::new(1)` を使っており、
`SYNVELIS_LIBRARY_DIR` を変えても cache key が衝突する
identity 欠陥があった。

## Implementation

### Changes

- `crates/synvelis-library/src/catalog.rs` + `lib.rs`:
  additive な `CatalogFetchMode { Normal (default),
  ForceRefresh }` を追加し、`LibraryCache::browse_with_mode`/
  `search_with_mode`・`catalog_page(mode)` を経由させた。
  `ForceRefresh` は fresh-hit を bypass して provider walk
  し、失敗時は既存 aged snapshot fallback を使う。
  `CatalogGeneration` bump で refresh してはならない
  （generation は caller-pinned key で、bump は offline
  fallback の aged snapshot を失わせる）。cursor
  continuation は mode check の前に return するため
  refresh しない。`lib.rs` は `CatalogFetchMode` を
  re-export。
- `crates/synvelis-library/tests/cache.rs`: forced
  revalidation の 3 test を追加 —
  `catalog_force_refresh_rewalks_within_ttl`（TTL 内で
  provider 再 walk・index 更新）、
  `catalog_force_refresh_never_bumps_generation_or_loses_
  fallback`（generation 不変・offline fallback 保持）、
  `catalog_force_refresh_mode_ignores_cursor_continuation`
  （refresh が発行した cursor は新 index で retire・
  cursor page は refresh しない）。`index_fp` は payload
  fingerprint のため、byte-identical rebuild では cursor
  が生存する — stale cursor 拒否の検証には provider
  entries の実変更が必要（test は `fixture.edit` で
  entry を追加してから refresh する）。
- `crates/synvelis-workspace/src/library_ui.rs`:
  `LibraryBackend` に `cache: Option<Arc<LibraryCache>>`
  を追加し、`LibraryViews::model_mut` が materialize 時に
  `model.set_cache(backend.cache.clone())` で各 view へ
  配線する（`set_backend` は既存 model へ propagate しない
  — registry と同じ lifetime 規則として doc comment 明記）。
  `LibraryViewModel::catalog_cache(provider)` は
  `ProviderKind::ProjectAssets` を cache 適格外として
  `None` を返し、それ以外は `self.cache` を返す。
  `catalog_browse`/`catalog_search` は cache 有りなら
  `browse_with_mode`/`search_with_mode`（generation は
  live provider に caller-visible revision が無いため
  `LIVE_CATALOG_GENERATION = CatalogGeneration(0)` —
  freshness は TTL + ForceRefresh が所有）、無しなら
  従来の direct `provider.browse`/`search` を
  `CacheError::from` で wrap する。`run_browse`/
  `run_search` は `CatalogFetchMode` を取り、
  `browse_refresh()` のみ `ForceRefresh`、他の listing
  path（`browse_scope`/`browse_more`/`search_set`/
  `search_clear`）は `Normal`。`fail_catalog` は
  `CacheError::Provider` を `fail_provider` へ verbatim
  写像し、非 provider cache error は
  `LibraryReason::Internal` + `cache-*` kind tag
  （`cache_error_tag`: `cache-io`/`cache-internal`/
  `cache-lease-exhausted`/`cache-full-download-required`/
  `cache-provider`）の typed fault にし、provider fault
  を捏造しない。
- `crates/synvelis-app/src/library_provider.rs`（新規）:
  `provider_id_for_root(&canonical_root) -> ProviderId` —
  canonical root path の SHA-256 先頭 16 bytes を
  big-endian u128 として読む stable id 導出。2 つの
  root spelling が canonicalize で収束すれば同一 id、
  distinct root は distinct id。unit test 3 件
  （distinct roots・同一 spelling 安定・canonicalize
  alias 収束・legacy 固定 id 非再利用）。
- `crates/synvelis-app/src/app.rs`:
  `set_credential_resolver` が resolver を attach した後、
  `library_backend.cache` があれば
  `cache.credentials_changed(&backend.principal)` を呼ぶ
  — credential epoch bump + 当該 principal の catalog/
  preview entry retire（保守的 invalidation。
  `Arc<dyn CredentialResolver>` に値等価は無く、epoch は
  in-memory のため closed-app の credential 変更は #91
  の実 credential lane まで不可視 — doc comment 明記）。
- `crates/synvelis-app/src/bin/synvelis-native.rs`:
  `compose_library_backend` が `SYNVELIS_LIBRARY_DIR` を
  一度だけ canonicalize し（失敗は typed degrade で
  backend unbound）、`provider_id_for_root(&canonical)`
  で id を導出、`LocalFolderProvider` を canonical path
  で構築する。新 env `SYNVELIS_LIBRARY_CACHE_DIR`: 設定
  時は `LibraryCache::open(&cache_dir, CachePolicy::
  default())` を `Arc` で `LibraryBackend.cache` に載せ、
  open 失敗は `eprintln` + `tracing::error` の typed
  diagnostic を残して `cache: None` の direct fallback
  に落とす（cache open 失敗で browse 全体を不可用に
  しない）。unset は cache 無し現行 direct 動作。
  module doc header に env を追記。
- `crates/synvelis-app/tests/common/library.rs`:
  `FakeProvider` に `browse_calls`/`search_calls`
  counter・`browse_error`/`search_error` scripted fault
  注入を追加し、`app_with_cache(tag, provider, policy)`
  helper（cache bound backend + 共有 `Arc<LibraryCache>`
  handle 返却）を追加。既存の `app_with*` 系は
  `cache: None` で現行 direct 経路を維持。
- `crates/synvelis-app/tests/library_cache.rs`（新規）:
  cache 経由 composition の 10 test（後述 Verification）。
- 残りの `LibraryBackend` 構築 site（`credential_
  resolver.rs`/`library_browser.rs`/`sv643_jobs_ledger.rs`/
  `sv646_pending_commit_replay.rs`/`library_ui.rs` test
  module）に `cache:` field を追記。
- `docs/test-specs/alib-05-browser-import-ux.md`:
  ALIB-CACHE-UX-1 cache lane 節（Rules/Examples/
  Non-goals）を追記。`docs/evidence/asset-library.md`:
  ALIB-03 の「計画のみ」drift を追記で是正（履歴書換で
  はなく更新根拠を明示）。

### 設計判断と却下案

- **`ProjectAssetsProvider` は cache 対象外（bypass）**:
  native composition に出ておらず、catalog revision が
  live project session の所有で generation ownership が
  未設計。`LIVE_CATALOG_GENERATION(0)` の下で cache に
  乗せると project 編集を跨いだ stale catalog を
  serve し得るため、`catalog_cache` で kind 判定して
  direct path を維持することを選択（仕様の「cache
  bypass か cache 対象外明記のどちらか」に対し
  bypass + 明記）。
- **credential invalidation は保守的 retire**:
  resolver 交換のたびに `credentials_changed` で
  principal の catalog/preview entry を退役させる。
  deep equality は不要（spec 明示）で、`Arc<dyn
  CredentialResolver>` に値等価手段が無い。version/
  epoch 案は cache 内部の既存機構（credential epoch
  + `retire_principal`）そのものであり、追加の外部
  version 管理を発明しない。
- **live provider の generation は `CatalogGeneration(0)`
  固定**: caller-pinned generation の正本は provider
  側の catalog revision であり、local folder 等の live
  provider には caller-visible revision が無い。
  freshness は TTL + ForceRefresh が所有し、generation
  を捏造 bump すると aged snapshot fallback が失われる
  ため 0 に固定した。
- **cache open 失敗は direct fallback**: `SYNVELIS_
  LIBRARY_CACHE_DIR` が指す path の open 失敗で
  browse 全体を不可用にしない — typed diagnostic
  （stderr + tracing）を残して `cache: None` で
  現行 direct 動作へ落とす。unset も同じ direct 経路。
- **provider id 導出は canonical root の SHA-256**:
  固定 `ProviderId::new(1)` は root 変更で cache key が
  衝突する。canonical path bytes の hash なら
  spelling alias が収束し root ごとに stable に分かれる。
  `sha2` は synvelis-app の既存依存で新規外部依存なし。

## Verification

- `crates/synvelis-library/tests/cache.rs`（3 test）:
  forced revalidation が TTL 内 walk・generation 不変・
  aged fallback 保持・cursor 非 refresh を固定。
- `library_ui.rs` unit（2 test）:
  `catalog_cache_hit_skips_walk_and_refresh_rewalks`・
  `catalog_cache_exempts_project_assets_provider` が
  Normal fresh hit の provider call 不増・refresh rewalk・
  ProjectAssets bypass を固定。
- `crates/synvelis-app/tests/library_cache.rs`（10 test）:
  fresh hit（browse+search・counter 不変）・forced
  refresh rewalk（browse/search 双方）・cursor 継続の
  index serve・offline `offline-cached`/transient `stale`
  の typed coverage・denied typed fault + index retire・
  uncached direct 維持・provider 別 key 分離・credential
  resolver 交換 retire・project reload rebind 後の cache
  生存を固定。
- `library_provider.rs` unit（3 test）: root→id 導出の
  distinct/stable/canonical 収束。
- lane 記録は `evidence/sv89/verification.md` の
  ALIB-CACHE-UX-1 section、受入写像は
  `evidence/sv89/acceptance-ledger.md` の同 section を
  参照。

## Deferred / Out of scope

- preview byte の `LibraryCache` 経由・verified 化 —
  ALIB-03/#87 領域のまま deferred（pin/full-object
  hash/verified 意味論が未解決）。
- waveform/decoder preview、実 GPUI mount（#114）、
  real network/server/credential-store acceptance（#91）、
  OS credential store、fault matrix closeout — task の
  NON-GOALS 通り。
- `run-app-native`/`sv_os_real` interactive lane —
  Coordinator gate（NotRun）。
- `SYNVELIS_LIBRARY_CACHE_DIR` 未設定時の cache 無し
  direct 動作は現行維持 — cache 有効化は明示 opt-in。
- `ProjectAssetsProvider` の cache generation ownership
  — live project catalog revision の pin 設計が別途必要。

# sv1001 — concurrent import residual races 修正 verification record

Issue `scarecrow173/synvelis#1001` の検証記録。PR #1000
（ALIB-05-MW1 two-window concurrent-import CAS lane）の headless
実行で観測された 2 つの concurrent import residual race を
`synvelis-library` の所有レイヤーで修正し、library・app 両層で
fail→pass を固定した。

- Date: 2026-12-13
- OS: Windows 11 x86_64（Orca worktree `sv1001-import-races`）
- 変更対象: `crates/synvelis-library/src/import.rs`（修正本体）、
  `crates/synvelis-library/tests/import.rs`（regression test）、
  `crates/synvelis-app/tests/library_native_mount.rs`（MW1 lane 更新 +
  same-digest lane 追加）、`docs/specs/alib-02-streaming-verified-import.md`、
  `docs/test-specs/alib-05-browser-import-ux.md`、
  `docs/knowledge/asset-library.md`。`Cargo.lock`・ruviform pin・
  production code（synvelis-app/workspace）は変更していない

## 対象 race と修正

1. **`reservation_floor` が sibling staging state に影響される race**
   — `reservation_floor` が staging dir 名（`import-<hex>` parse）と
   `manifest.import_id` を max に含めていたため、band-seeded な大きな
   reserved raw を持つ sibling manifest が floor を吊り上げ、後から
   submit された小さい caller-chosen `import_id` が
   `import_id <= floor` の `JobState` gate で失敗した。
   `import_id` は generator が発行する予約ではなく caller-chosen の
   冪等キーなので、floor の計算対象から dir 名 parse と
   `manifest.import_id` を除外し（asset/source/clip の generator draw
   のみを計数）、`import_id <= floor` の `JobState` 拒否を削除した。
   `import_id` 一意性は従来通り staging dir + manifest
   replay/conflict + `applied_imports` registry が担う。
2. **same-digest 並行 import の `CreateNew` stat→publish TOCTOU** —
   content-addressed blob destination で、同一 digest の 2 import が
   `stat→NotFound` を観測した後に `PublishMode::CreateNew` で競合し、
   敗者が `DestinationExists`+`NotPublished` で terminal
   `recoverable{publish-failed}` になった。`publish_blob` を
   bounded observe→create loop（`PUBLISH_OBSERVE_ROUNDS = 4`）に
   再構成し、`DestinationExists`+`NotPublished` を publish 失敗では
   なく並行 publish の信号として扱う — 次 round で `blobs.stat` が
   勝者の bytes を `verify_existing_blob` で検証し `Reused` へ収束
   する。bound 超過時は実 diagnostic を持つ正直な publish failure。

## Regression test（fail→pass 記録）

### synvelis-library 層（`cargo test -p synvelis-library --test import`）

修正前（`src/import.rs` を stash して pre-fix 状態で実行）に 3 件全て
決定的に失敗することを確認済み:

| test | pre-fix 結果 |
| --- | --- |
| `small_import_id_is_not_gated_by_sibling_reservation_floor` | `ImportError::JobState { detail: "import_id import-…0b collides with a durable reservation (floor 4611686018427387904)" }` |
| `concurrent_small_import_ids_survive_in_flight_sibling` | parked sibling manifest（hash-scale import_id + band-drawn entity ids）存在下で import_id 11/22/33 の 3 並行 submit が全て同 `JobState` floor collision |
| `concurrent_same_digest_imports_converge_to_reuse` | `ImportError::PublishFailed { kind: DestinationExists, phase: Publish, effect: NotPublished, … }` — barrier 同期した 2 `CreateNew` の敗者が publish-failed |

修正後: 3 件全て Pass。`tests/import.rs` 計 28/28 Pass
（既存 25 + 新規 3）、`mise run test synvelis-library` 全 suite
0 failed。

### synvelis-app 層（`cargo test -p synvelis-app --test library_native_mount two_windows --test-threads=1`）

`src/import.rs` stash の pre-fix 状態で 2 件とも失敗、復元後に Pass:

| test | pre-fix 結果 | post-fix |
| --- | --- | --- |
| `two_windows_concurrent_imports_commit_one_and_stale_the_other` | `import-…07` の ledger terminal が `{"kind":"failed","reason":"job-state","detail":"import_id import-…07 collides with a durable reservation (floor 8)"}` — 先行 `import-…08` の durable manifest が floor を 8 に吊り上げた決定的 interleave | Pass — `import-…07` committed-live、`import-…08` stale→rebase+retry で rev0+2 に収束 |
| `two_windows_same_digest_imports_converge_to_reuse`（新規） | `import-…07` の ledger terminal が `{"kind":"recoverable","reason":"publish-failed","detail":"publish failed (destination already exists at publish, not published): ruviform-io-file: publish failed in publish phase: destination already exists (op-24) — effect: not published, durability: file synced","stage":"materializing"}` — `GatePublisher` が両 publish を `stat→NotFound` 後に park させ `CreateNew` race を決定的に発火 | Pass — 勝者 `created`・敗者 `reused` の manifest 記録、両 `content_digest` 一致、CAS/rebase/retry は distinct-bytes lane と同一契約 |

MW1 lane の変更点: 従来の workaround（submit 逐次化 + 後続 id を
`JOB_ID_BAND` scale `1<<20` に配置）は撤去し、決定的な race-1
interleave（先行 `import-…08` の durable manifest 待機 → 小さい
`import-…07` を submit）に置き換えた。修正前はこの経路が
`job-state` floor collision で失敗することを確認済み。
distinct-bytes workaround は commit CAS 試験の分離目的で維持し、
same-digest 層は新規 test が担う。

## 正規 lane 結果

| lane | command | 結果 |
| --- | --- | --- |
| fmt | `mise run fmt-check` | Pass（初回は新規コードの整形差分を `mise run fmt` で修正後 Pass） |
| check | `mise run check synvelis-library` | Pass |
| lint | `mise run lint synvelis-library` | Pass（`-D warnings`、warning 0） |
| test | `mise run test synvelis-library` | Pass（全 suite 0 failed） |
| test | `mise run test synvelis-app` | 初回 `LNK1102` linker OOM（sv89 ledger 記録済みの環境 resource 制約・test binary 並列 link）→ `CARGO_BUILD_JOBS=4` で再実行 Pass（全 suite 0 failed、`library_native_mount` 10/10） |
| check | `mise run check synvelis-app` | Pass（`cargo check --locked --all-targets`、9.85s）— judge REJECT 対応で追加実行 |
| test | `mise run test-app-uitest` | 初回 `LNK1123` linker COFF 破損（`LNK1102` と同系の環境 resource 制約・test binary 並列 link）→ `CARGO_BUILD_JOBS=4` で再実行 Pass（`cargo test -p synvelis-app --features uitest` 全 suite、98 test binaries 全て `ok`・0 failed、artifact-dependent L1 lane は設計通り ignored）— judge REJECT 対応で追加実行 |
| test（対象絞り・補助記録） | `cargo test -p synvelis-app --test library_native_mount two_windows --test-threads=1` | Pass 2/2（default feature lane）— raw cargo は完了証拠ではなく fail→pass 切り分け用の補助記録 |
| test（uitest lane・対象絞り・補助記録） | `CARGO_BUILD_JOBS=4 cargo test --locked -p synvelis-app --features uitest --test library_native_mount two_windows -- --test-threads=1` | Pass 2/2（`rvf.uitest.v1` seam を内包する uitest feature build、同一 test が feature 非依存で両 lane を通過）— raw cargo は完了証拠ではなく補助記録。canonical lane は上記 `mise run test-app-uitest` |
| lint | `mise run lint synvelis-app` | Pass（`-D warnings`） |

前回 Pass 済みの lane（fmt / check・lint・test synvelis-library /
test synvelis-app / lint synvelis-app）は head `cee6ac0b` のコードに
対して実行済みであり、今回の追記は evidence/PR 本文のみでコード
差分がないため再実行していない。judge REJECT で不足と指摘された
canonical lane（`mise run check synvelis-app`、全量
`mise run test-app-uitest`）のみを本ラウンドで追加した。

## NotRun

- GUI-L2 / real GUI（synvelis#114 系）: NotRun — headless
  FakeDriver lane の範囲外。実 OS window・実 provider の受入は
  引き続き deferred で、headless Pass を real 受入に昇格しない。

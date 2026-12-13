# sv#89 verification evidence — ALIB-05 Browser/Import UX headless view-model + syn.library.* ops + ViewSpec

Slice: `synvelis-workspace::library_ui` に Asset Library
Browser/Import UX の headless view-model（per-view
`LibraryViewModel`・typed wire DTO・`LibraryViews`
registry）と driver-neutral `ViewSpec` projection
（`library_spec`）を実装し、`synvelis-app` に
`syn.library.providers`/`visual`/`view`/`action` の 4 op
を配線。browse/coverage/search/stat/pin/preview/import/
drag ghost を typed state として投影し、unsupported/
offline/missing/stale/cancelled を empty・成功・generic
error に collapse させない。HEADLESS ONLY — 実 GPUI
mount（#114）・実 provider/network/credential（#91）・
v5 real-data import（#86）は対象外。

## Environment

| Field | Value |
| --- | --- |
| Synvelis commit | `7bedcbaa44cae7f496adf59452846324f5d94da0`（branch `scarecrow173/sv89-alib05-browser` base = origin/main HEAD）+ this change set（uncommitted） |
| OS | Windows (win32), NTFS |
| Toolchain | rustc 1.99.1 (58cf8f9c3, mise managed; CI pin 1.99.0 in mise.ci.toml) |
| Cargo.lock Ruviform SHA | `ac10a2f7761c08db73aebd861c0a5c1f53f269b7`（変更なし — `synvelis-workspace` → `synvelis-library` dep edge のみ追加） |
| Schema | `SCHEMA_VERSION = 14` |
| Provider / Import ports | scripted in-memory `FakeProvider`（`tests/common/library.rs`）・temp-dir `ImportStore` + `LocalBlobDir` + `StagedBlobPublisher`。network/credential/実データ不使用 |

## Commands run (canonical = mise)

| Command | Exit | Result |
| --- | --- | --- |
| `mise run fmt` | 0 | pass — `cargo fmt --all` で整形適用 |
| `mise run check synvelis-workspace` | 0 | pass（`cargo check --locked --all-targets -p synvelis-workspace`） |
| `mise run check synvelis-app` | 0 | pass（`cargo check --locked --all-targets -p synvelis-app`） |
| `mise run lint synvelis-workspace` | 0 | pass（`cargo clippy --locked --all-targets -p synvelis-workspace -- -D warnings`、warning 0） |
| `mise run lint synvelis-app` | 0 | pass（`cargo clippy --locked --all-targets -p synvelis-app -- -D warnings`、warning 0） |
| `mise run test synvelis-workspace` | 0 | pass — 全 test binary 成功。`library_ui` unit 14 件を含む（`search_mode_survives_refresh_and_more`/`preview_cancel_does_not_poison_later_plan` regression 含む） |
| `mise exec -- cargo test -p synvelis-app --test library_browser` | 0 | pass — 16/16（op 登録/dispatch・view lifecycle・unbound backend typed・browse paging・search/stat/pin/preview・unsupported typed・provider switch invalidation・drag ghost・malformed params・verified import CommittedLive + idempotent replay・import boundary faults・stale-revision rebase/retry・backend persistence across project.new） |
| `mise run check-headless-deps` | 0 | pass — "no GUI framework deps in 12 headless crates"（`library_ui.rs` は `ruviform_ui::view` の driver-neutral spec 型のみ使用・GUI/GPU/WebView 依存なし） |
| `mise run check-app-native` | 0 | pass（`cargo check -p synvelis-app --features native --all-targets`。`proc-macro-error2 v2.0.1` の future-incompat warning は既存依存のもので本 change set と無関係） |
| `mise exec -- prek run --all-files` | 0 | pass（trailing-whitespace/end-of-file/check-yaml/check-toml/mixed-line-ending/byte-order-marker/detect-private-key 全 pass・check-illegal-windows-names は対象なし skip・actionlint pass） |

## Auxiliary evidence (canonical = mise, cargo direct)

`cargo test -p synvelis-app --test library_browser` —
16 passed / 0 failed（`mise exec --` 経由で実行。direct
cargo は開発中の反復確認用で、正式記録は mise 経路）。

Doc 仕上げ pass で direct cargo 相当を再確認:
`cargo test --locked -p synvelis-workspace`（全 suite
green・`library_ui` unit 14/14）、`cargo test --locked
-p synvelis-app`（全 suite green・`library_browser`
16/16）、`cargo check --locked --all-targets
-p synvelis-workspace`、`cargo clippy --locked
--all-targets -p synvelis-workspace -p synvelis-app --
-D warnings`、`cargo fmt --all -- --check`、
`node tools/check-headless-deps.mjs`、
`cargo check -p synvelis-app --features native
--all-targets` — 全て exit 0。

## Doc index 再生成

- `node .agents/skills/impl-doc/scripts/sync_impl_index.js
  --kind ir --apply` → `docs/impl/ir/README.md` に
  `alib-05-browser-import-ux.md` 追加（exit code は実行結果
  を確認）
- `node .agents/skills/doc-maintenance/scripts/
  doc_maintenance.js index apply --dir docs/test-specs` →
  `docs/test-specs/README.md` 更新
- `sync_impl_index.js --kind exp --apply` → exp `.md`
  memo は index 対象外（`.jsonl` のみ管理）のため
  IN-SYNC 見込み

## NotRun

- `*-msrv` 系・`lint-full`/`test-full`/`build-full`/
  `verify-full` — Daily Full CI 委譲（POLICIES.md §5:
  ローカル検証は変更範囲に比例）。
- `mise run check-app-native` 以外の feature lane —
  `lint-app-native`/`build-app-native`/`test-app-gpui`/
  `check-app-gpui`/`check-app-webview` 等は未実行
  （`check-app-native` は pass）。実 GPUI mount・実
  window/IME/accessibility は synvelis#114。
- 実 provider・実 network・実 credential store —
  synvelis#91（ALIB-07 fault matrix）と #88/#90/#331 が
  Owner。本 slice の provider は scripted `FakeProvider`。
- v5 real-data import・`inspect_imports` の stage-level
  manifest recovery op — synvelis#86。
- `syn.library.jobs` cross-view recovery ledger・
  `CallOutcome::Job` wrapping（mid-flight cancel の job
  thread 化）— deferred、別 slice。
- `LibraryCache`-backed preview（ALIB-03/#87 領域）。
- `test-rt`/`test-recording-real-input`/
  `test-recording-real-fs`/`test-project-real-fs` 等の
  real-device lane — 本 slice と無関係・hardware 依存の
  ため未実行。
- OS-L1/GUI-L2/EXT-L3 の Windows 実機 lane・macOS/Linux —
  POLICIES.md の利用条件成立まで Deferred。

## Known limitation（修復しない・正直記録）

- `syn.library.*` op は全て service thread 同期実行
  （`syn.vcs.*` と同じ discipline）。長時間 preview
  fetch/import で thread を占有し得る。preview read loop
  は協調 `CancellationToken` を chunk 間で見るため、
  `CallOutcome::Job` 化は contract 変更なしに後続可能。
- preview は `provider.open_preview` 直読み（bounded・
  unverified、`Ready{cached:false}` 固定）—
  `LibraryCache` 経由 preview ではない。
- `import.submit` の `Io`/`Corrupt`/`PublishFailed`/
  `JobState` `ImportError` は `ImportUiState::Failed
  {reason:"internal"}` に丸められる（`IntegrityMismatch`/
  `CommitRejected`/`PublishIndeterminate`/`Provider`/
  `StaleRevision`/`IntegrityConflict` は typed）—
  stage manifest の `Recoverable` resume 等の細かい
  typed 回復は `syn.library.jobs` slice の責務。
- `ProviderContext` は `LibraryBackend` が principal のみ
  を持ち budget/deadline/credential は未配線 — 実
  provider 配線（#91）で拡張が必要。
- `import.cancel` action は存在しない — 同期 op のため
  import 途中 cancel の UI 経路はなく、`ImportUiState::
  Cancelled` は provider/import 層の cancelled の写像のみ。
- `library_ui.rs` は view-model・action・wire DTO・ViewSpec
  projection・registry を単一モジュールに収める（約 3000
  行）。責務は型で分離済みだが、実 provider 配線・jobs
  ledger 追加時に分割を検討する余地がある。

## ALIB-05 native mount slice（2026-11-24、追記）

Slice: `synvelis-native` の製品 composition が env-gated で
実 `LocalFolderProvider`（`SYNVELIS_LIBRARY_DIR`）と実
`ImportStore`/`LocalBlobDir`/`StagedBlobPublisher`
（`SYNVELIS_PROJECT_DIR`）を bind し、`SYNVELIS_ASSET_LIBRARY`
gate で `syn.library.visual{action:"open"}` → `syn.library.view`
返却 ViewSpec を verbatim で `ViewHost`/`MountSpec::Library`
に mount する経路を headless 検証で固定。shell 側は
`synvelis.library` target action を `syn.library.action` へ
route し、`syn.library.*` dispatch で dirty mark → run loop /
uitest adapter が spec 再読み → 変更時のみ `update_view`
push。HEADLESS ONLY — 実 OS window/GUI（#114）は対象外。

### Environment

| Field | Value |
| --- | --- |
| Synvelis commit | `d151716e66d69e89cebbcd93aedb06f53c424906`（branch `feat/89-alib05-native-mount` base = origin/main HEAD）+ this change set（uncommitted） |
| OS | Windows (win32), NTFS |
| Toolchain | rustc 1.99.1（mise managed; CI pin 1.99.0 in mise.ci.toml） |
| Cargo.lock Ruviform SHA | 変更なし（synvelis-app crate 内変更のみ） |
| Provider / Import ports | 実 `LocalFolderProvider`（temp-dir fixture root — 製品と同じ provider 種別・fake 不使用）・実 `ImportStore`/`LocalBlobDir`/`StagedBlobPublisher`（temp-dir project media root） |

### Commands run (canonical = mise)

| Command | Exit | Result |
| --- | --- | --- |
| `mise run fmt` | fail | **`cargo fmt --all` が `os error 206`（ファイル名または拡張子が長すぎます）で失敗** — workspace 全 member を 1 回の rustfmt 呼び出し（約 30KB コマンドライン）で処理するため Windows コマンド長制限超過。本 change set 起因ではない環境制約（下記 NotRun 参照） |
| `mise exec -- cargo fmt --package synvelis-app -- --check` | 0 | pass — 本 slice が変更した全ファイル（synvelis-app crate）は rustfmt 準拠を確認 |
| `mise run check synvelis-app` | 0 | pass（`cargo check --locked --all-targets -p synvelis-app`） |
| `mise run lint synvelis-app` | 0 | pass（`cargo clippy --locked --all-targets -p synvelis-app -- -D warnings`、warning 0。`large_enum_variant` 対応で `MountSpec::Library` は `Box<ViewSpec>`、`too_many_lines` 対応で `dispatch_window_action` 抽出） |
| `mise run test synvelis-app` | 0 | pass — 全 suite green。`library_native_mount` 6/6（uitest-gated 1 件は下記 lane） |
| `mise run check-app-native` | 0 | pass（`cargo check -p synvelis-app --features native --all-targets`） |
| `mise run lint-app-native` | 0 | pass |
| `mise run build-app-native` | 0 | pass — `synvelis-native` binary link 成功 |
| `mise run check-app-uitest` | 0 | pass（`--features uitest`） |
| `mise run lint-app-uitest` | 0 | pass |
| `mise run test-app-uitest` | 0 | pass — `library_native_mount` 7/7（`uitest_adapter_pushes_refreshed_library_spec` 含む） |
| `mise exec -- prek run --all-files` | 0 | pass — 全 hook green |

### NotRun（本 slice・正直記録）

- `mise run fmt`（`cargo fmt --all`）— `os error 206` で実行
  不能。Windows のコマンドライン長制限に由来する環境制約で、
  base commit でも同一（本 change set 無関係）。代替として
  `cargo fmt --package synvelis-app -- --check`（変更全
  ファイルを含む）で rustfmt 準拠を確認済み。
- 実 OS window/GPU/IME/focus/keyboard の受入 — synvelis#114
  deferred（headless 検証のみ）。

### Known limitation（本 slice・正直記録）

- ~~binding admission 制約~~ **2026-11-24 解消**:
  `binding.rs::decode_view_command` の params admission に
  `synvelis.library` を追加済み（Coordinator 承認・lease
  拡張 — `LIBRARY_TARGET` const を binding.rs に集約し
  shell.rs は import 側）。mounted spec control のコマンド
  経路は `library_command_intent_decodes_and_routes_to_
  library_action`（Button params verbatim・entries table
  `select{row}`→`entry.select{locator}`・dirty mark）と
  `library_command_intent_rejects_params_on_non_admitted_
  target`（admission の狭さ pin）で `rvf.ui.command.v1`
  wire から end-to-end 検証済み（check/lint/test
  synvelis-app・uitest 3 lane 再検証 green）。
- `SYNVELIS_LIBRARY_DIR`/`SYNVELIS_PROJECT_DIR`/
  `SYNVELIS_ASSET_LIBRARY` は dev 向け env gate —
  未設定時は backend unbound のまま typed `unavailable`
  fault を返し、session は継続する（fail-closed・殺さない）。

## ALIB-05 import jobs lane（2026-11-25、追記）

Slice: `preview.fetch`/`import.submit`/`import.retry` を
service-thread 同期実行から job 化。`Service::call` 経路は
`CallOutcome::Job`（ruviform job lane）、直接 `op_library_action`
経路は app spawn の worker thread（`DirectJobDrive`）で同一
`run_plan_job` 本体を実行。app 所有 `syn.library.jobs` ledger
（`LibraryViews.jobs`・`Arc<Mutex<LibraryJobLedger>>`）が
cross-view の進行・cancel・typed terminal を投影し、import
commit は scratch `ProjectController` 上の dry-run →
`pending_commit` park → service thread `reconcile_jobs`
replay の job/commit split。`import.cancel` action が
`import_id`/`job_key` addressing の cooperative cancel。
HEADLESS ONLY — 実 OS window（#114）・実 provider（#91）・
v5 real-data（#86）・process 再起動越し recovery は対象外。

### Environment

|| Field | Value |
|| --- | --- |
|| Synvelis commit | `227df937f9b2aa8fbde471e260cb6f256ba3d952`（branch `scarecrow173/sv89-alib05-import-jobs` base = origin/main HEAD）+ this change set（uncommitted） |
|| OS | Windows (win32), NTFS |
|| Toolchain | rustc 1.99.1（mise managed; CI pin 1.99.0 in mise.ci.toml） |
|| Cargo.lock Ruviform SHA | `20dc41f71c47674b3e51d1eb0921124b94f8bfaf`（変更なし） |
|| Provider / Import ports | scripted in-memory `FakeProvider` + `Gate`/`GatedReader`/`GatePublisher`/`FailOncePublisher` gate fixture（`tests/common/library.rs`）・temp-dir `ImportStore` + `LocalBlobDir` + `StagedBlobPublisher`。network/credential/実データ不使用 |

### Commands run (canonical = mise)

|| Command | Exit | Result |
|| --- | --- | --- |
|| `mise run fmt` | fail | **`cargo fmt --all` が `os error 206` で失敗**（既知の Windows コマンド長制限・mount lane と同一の環境制約で base commit でも同一） |
|| `cargo fmt -p <全 15 member> -- --check` | 0 | pass — workspace 全 15 package を個別 `--check` で rustfmt 準拠確認（`synvelis-theme`/`project`/`library`/`recording`/`recording-poc`/`player`/`render`/`workspace`/`gateway`/`automation`/`script`/`script-luau`/`cli`/`mcp-poc`/`app`） |
|| `mise run check synvelis-workspace` | 0 | pass |
|| `mise run check synvelis-app` | 0 | pass |
|| `mise run check synvelis-project` | 0 | pass |
|| `mise run lint synvelis-workspace` | 0 | pass — `-D warnings` で warning 0（`needless_pass_by_value`/`collapsible_if`/`too_many_lines`/`large_enum_variant`/`doc_markdown`/`used_underscore_binding` 等を修正・`Box<LibraryJobPlan>` 化） |
|| `mise run lint synvelis-app` | 0 | pass — `-D warnings` で warning 0 |
|| `mise run lint synvelis-project` | 0 | pass — `-D warnings` で warning 0 |
|| `mise run test synvelis-workspace` | 0 | pass — 全 suite green（`library_ui` unit test 含む） |
|| `mise run test synvelis-app` | 0 | pass — 全 suite green。`library_browser` 24/24（job lane 8 test 含む）・`library_native_mount` 8/8 |
|| `mise run test synvelis-project` | 0 | pass — 全 suite green（`new_at_revision` 含む） |
|| `mise run test-rt` | 0 | pass — `cargo test --workspace --locked rt_` 全 green |
|| `mise run check-headless-deps` | 0 | pass — "no GUI framework deps in 12 headless crates" |
|| `mise run check-app-native` | 0 | pass（`cargo check -p synvelis-app --features native --all-targets`。`proc-macro-error2 v2.0.1` future-incompat は既存依存由来） |
|| `mise run lint-app-native` | 0 | pass |
|| `mise run build-app-native` | 0 | pass — `synvelis-native` binary link 成功 |
|| `mise run check-app-uitest` | 0 | pass（`--features uitest`） |
|| `mise run lint-app-uitest` | 0 | pass |
|| `mise run test-app-uitest` | 0 | pass — `library_browser` 24/24・`library_native_mount` 9/9（uitest-gated `uitest_adapter_pushes_refreshed_library_spec` 含む） |
|| `mise exec -- prek run --all-files` | 0 | pass — 全 hook green |

### Job lane test 写像（library_browser 24 test）

既存 16 test は action 後に `wait_job`/`wait_stage` で job
drain を行う形に追随。新規 8 test が job lane を固定:

- `job_ack_and_ledger_wire_shape` — `{job_key,queued:true}`
  ack と `syn.library.jobs` wire entry の verbatim 投影。
- `import_submit_dedups_in_flight` — live key の resubmit は
  `in-flight`（1 ImportId = 1 job・cross-view）。
- `import_cancel_mid_flight_then_retry_recovers` — publish
  手前で `GatePublisher` park → `import.cancel` → typed
  `Cancelled` → `import.retry` で commit 完遂。
- `import_publish_failure_is_recoverable_and_resumes` —
  `FailOncePublisher` で `Recoverable{stage}` terminal →
  resubmit で `committed-live` まで収束。
- `import_cancel_is_cross_view` — 別 view からの
  `import_id`/`job_key` addressing cancel。
- `view_close_leaves_job_in_ledger` — view close 後も
  ledger entry・terminal receipt が残る。
- `preview_fetch_job_cancels_cooperatively` — `GatedReader`
  mid-read で cancel token 観測 → `Cancelled`。
- `job_actions_run_through_runtime_job_lane` —
  `Service::call` の `CallOutcome::Job` ack `{job,label}`・
  `rt.poll` の `Event::Job{Finished}`・reconcile が
  `committed-live` に着地する runtime lane。

### NotRun（本 slice・正直記録）

- `mise run fmt`（`cargo fmt --all`）— `os error 206` で実行
  不能（Windows コマンド長制限・base commit でも同一の
  環境制約）。代替として全 15 package 個別の `cargo fmt
  -p <pkg> -- --check` で準拠確認済み。
- ledger の永続化・process 再起動越しの job recovery —
  in-memory ledger のみ、durable manifest 側の stage
  recovery（`Recoverable`/`import.retry`）は計測済み。
- 汎用 runtime `job.cancel` wire からの cancel —
  `import.cancel` action の shared token 経路のみ計測。
- 実 OS window・実 provider/network/credential・v5
  real-data — #114/#91/#86 deferred。

### Known limitation（本 slice・正直記録）

- commit は `reconcile_jobs` が read 経路（
  `op_library_view`/`op_library_action`/`syn.library.jobs`）
  で行う lazy 設計 — parked commit はいずれかの read で
  着地するまで project に反映されない。worker からの即時
  commit push 経路は存在しない（service thread 所有権を
  守るための意図的設計）。
- direct `op_library_action` 経路は `DirectJobDrive` で
  progress event を発行しない — progress は ledger
  projection（`stage`/`progress`）経由でのみ観測可能。

## ALIB-05-MW1 two-window concurrent-import CAS lane（2026-12-13、追記）

Slice: `LIB-IMPORT-07 multiple windows` 残件へ向けた
headless two-window concurrent-import CAS/recovery の
characterize。2 つの `AssetLibrary` view が別
`NativeShell`+`FakeDriver` window で 1 project を共有し、
2 つの distinct gated import が `commit-pending` に並ぶ
とき、reconcile が一方を `committed-live`・他方を typed
`stale-revision` にし、origin window の `import.rebase`+
`import.retry` が完遂して両 window が同一
`syn.library.jobs` を読む契約を test-first で固定。
**契約は既に成立しており violated invariant は無い**
— production 変更を伴わない pure characterization。
fixture 追加は `FakeProvider::with_asset_bytes`（provider
ごとの distinct bytes で content-addressed blob
destination を分離）のみ。HEADLESS ONLY — 実 OS
window 2 面・GUI-L2（#114）・実 provider（#91）・
v5 real-data（#86）は対象外。

### Environment

||| Field | Value |
||| --- | --- |
||| Synvelis commit | `9b3a70c0e644fb651f94f8b396ab74f9b565357b`（branch `scarecrow173/sv89-mw1-import-cas` base = origin/main HEAD）+ this change set |
||| OS | Windows (win32), NTFS |
||| Toolchain | rustc 1.99.1（mise managed; CI pin 1.99.0 in mise.ci.toml） |
||| Cargo.lock Ruviform SHA | 変更なし |
||| Provider / Import ports | scripted in-memory `FakeProvider`×2（`with_asset_bytes` で distinct bytes）+ `Gate`/`GatePublisher` gate fixture（`tests/common/library.rs`）・temp-dir `ImportStore` + `LocalBlobDir` + `StagedBlobPublisher`。network/credential/実データ不使用 |

### Commands run (canonical = mise)

||| Command | Exit | Result |
||| --- | --- | --- |
||| `mise run fmt-check` | 0 | pass |
||| `mise run check synvelis-app` | 0 | pass（`cargo check --locked --all-targets -p synvelis-app`） |
||| `mise run lint synvelis-app` | 0 | pass（`cargo clippy --locked --all-targets -p synvelis-app -- -D warnings`、warning 0。`too_many_lines` は `#[allow]` で sequential scenario を明示） |
||| `mise run test synvelis-app` | 0 | pass — 全 suite green。`library_native_mount` 9/9（新規 MW1 test 含む・default feature lane） |
||| `mise run test-rt` | 0 | pass — `cargo test --workspace --locked rt_` 全 green |
||| `mise run check-headless-deps` | 0 | pass — "no GUI framework deps in 12 headless crates" |
||| `mise run check-app-uitest` | 0 | pass（`--features uitest`） |
||| `mise run lint-app-uitest` | 0 | pass |
||| `mise run test-app-uitest` | 0 | pass — `library_native_mount` 10/10（uitest-gated `uitest_adapter_pushes_refreshed_library_spec` + MW1 test を含む全 10 件・default lane は gated test を除く 9/9）。初回実行は GPUI test binary 並列 link の linker OOM（`LNK1102`・環境 resource 制約）で fail → `CARGO_BUILD_JOBS` 上限付き再実行で green。件数は 2026-12-13 の再実行で確認（`Running tests\library_native_mount.rs` → `running 10 tests` → `test result: ok. 10 passed; 0 failed`） |
||| `mise run check-app-native` | 0 | pass（`cargo check -p synvelis-app --features native --all-targets`。`proc-macro-error2 v2.0.1` future-incompat は既存依存由来） |
||| `mise run lint-app-native` | 0 | pass |
||| `mise run build-app-native` | 0 | pass — `synvelis-native` binary link 成功 |
||| `mise exec -- prek run --all-files` | 0 | pass — 全 hook green |

production code（`synvelis-app`/`synvelis-workspace`）の
変更は無いため `check/lint/test synvelis-workspace` は
本 slice の対象外（workspace production fallback 未使用）。

### MW1 test 写像（library_native_mount: default lane 9 件 / uitest lane 10 件）

新規 1 test が契約を固定:

- `two_windows_concurrent_imports_commit_one_and_stale_
  the_other` — 2 view・2 `NativeShell`+`FakeDriver`
  window・2 provider（distinct bytes）・2 import が
  `commit-pending` に並ぶ。w2 の `syn.library.jobs` read
  が 1 回の reconcile で `import-…07`→`committed-live
  {revision:rev0+1,reused:false}`・`import-…1048576`→
  `stale-revision{expected:rev0,actual:rev0+1}` を投影。
  w3 の同 op が byte-identical な ledger を返し、
  per-view surface は各 spawning view に materialize。
  w3 の `import.rebase`+`import.retry` が `committed-live
  {revision:rev0+2,reused:false}` に収束。最終 ledger は
  両 window で一致、`asset_id`/`source_id` は distinct、
  `syn.library.imports` の durable manifest 2 行は
  `applied:true`/`stage:"committed"`、rebase 済み行の
  `expected_project_revision` は `rev0+1` を保持。

### NotRun（本 slice・正直記録）

- GUI-L2・実 OS window 2 面・実 provider/network/
  credential・v5 real-data — #114/#91/#86 deferred。
  headless の Pass を実 GUI 受入に昇格しない。
- `mise run fmt`（`cargo fmt --all`）— 既知の
  `os error 206`（Windows コマンド長制限）環境制約。
  `mise run fmt-check`（batched rustfmt --check）が
  pass で代替確認済み。
- `test-full`/`verify-full` 等 Daily Full CI 委譲 lane。

### Known limitation / residual finding（本 slice・正直記録）

- **`reservation_floor` concurrent-submit race**:
  `synvelis-library` の `reservation_floor` が sibling
  staging dir/manifest の reserved raw を数えるため、
  並行 submit で先に staging dir を作った job が floor
  を吊り上げ、より小さい caller-chosen `import_id` の
  job が `job-state` で失敗し得る（uitest lane で観測）。
  `synvelis-library` は本 slice の変更 boundary 外のため
  修正せず、test は submit 逐次化（先行 manifest の
  durable 化を待機）+ 後続 `import_id` を `1<<20`
  （`JOB_ID_BAND` scale）に置いて決定的にした。
  import_id mint 経路の採番次第で実害の有無が変わる
  ため別途 triage 推奨。
- **same-digest publish `CreateNew` race**:
  content-addressed blob destination（SHA-256 digest
  由来）を同一 bytes の並行 import が共有すると
  `PublishMode::CreateNew` で衝突し、敗者は
  `recoverable{publish-failed}` terminal になる
  （stat→publish の TOCTOU・retry の reuse 経路で収束）。
  本 lane は provider ごとの distinct bytes で分離。

## ALIB-05-MW2 job projection lane（2026-12-13、追記）

Slice: `LIB-IMPORT-07 multiple windows` 残件のうち View
projection 側 — app 所有 `LibraryJobLedger` を唯一の
進行元に、`syn.library.view` の driver-neutral
`ViewSpec` へ job key/kind/view/state/stage/progress/
terminal を deterministic に投影する。attach 済み全
Asset Library window が runtime job event 後に fresh
spec を受け取り、非 spawning view/window でも同じ job
を `job_key` 単位で観測して `import.cancel`
addressing を失わない。browse/selection/pin 等の
view-local state は混線させない。HEADLESS ONLY —
実 OS window・実 GPUI mount 描画・実 provider/network/
credential・v5 real-data は対象外。

### Environment

|||| Field | Value |
|||| --- | --- |
|||| Synvelis commit | `b19b7d0592892ae62a57926f317e6613b94c4f3a`（branch `scarecrow173/sv89-mw2-job-projection` base = origin/main HEAD）+ this change set |
|||| OS | Windows (win32), NTFS |
|||| Toolchain | rustc 1.99.1（mise managed; CI pin 1.99.0 in mise.ci.toml） |
|||| Cargo.lock Ruviform SHA | 変更なし |
|||| Provider / Import ports | scripted in-memory `FakeProvider`・`Gate`/`GatePublisher` gate fixture（`tests/common/library.rs`）・temp-dir `ImportStore` + `LocalBlobDir` + `StagedBlobPublisher`。network/credential/実データ不使用 |

### Commands run (canonical = mise)

|||| Command | Exit | Result |
|||| --- | --- | --- |
|||| `mise run fmt-check` | 0 | pass（初回は新規コードの format 差分で fail → `mise run fmt` で修正後 green） |
|||| `mise run check synvelis-workspace` | 0 | pass（`cargo check --locked --all-targets -p synvelis-workspace`） |
|||| `mise run lint synvelis-workspace` | 0 | pass（`cargo clippy --locked --all-targets -p synvelis-workspace -- -D warnings`、warning 0） |
|||| `mise run test synvelis-workspace` | 0 | pass — 全 suite green（`library_ui` determinism unit test 含む） |
|||| `mise run check synvelis-app` | 0 | pass |
|||| `mise run lint synvelis-app` | 0 | pass（初回は test 内 `similar_names` で fail → binding 名修正後 green） |
|||| `mise run test synvelis-app` | 0 | pass — 全 suite green。`CARGO_BUILD_JOBS=4` 付き（初回は test binary 並列 link の linker OOM `LNK1102` で fail → 上限付き再実行で green。MW1 lane と同じ環境制約）。`library_browser` 25/25・`library_native_mount` default lane 11/11（新規 2 test 含む） |
|||| `mise run check-app-uitest` | 0 | pass（`--features uitest`） |
|||| `mise run lint-app-uitest` | 0 | pass（初回は uitest-gated test の `too_many_lines` で fail → sequential scenario の `#[allow]` 慣行で green） |
|||| `mise run test-app-uitest` | 0 | pass — `library_native_mount` 13/13（uitest-gated 2 件含む）・`library_browser` 25/25。`CARGO_BUILD_JOBS=4` 付き |
|||| `mise run check-app-native` | 0 | pass（`cargo check -p synvelis-app --features native --all-targets`。`proc-macro-error2 v2.0.1` future-incompat は既存依存由来） |
|||| `mise run lint-app-native` | 0 | pass |
|||| `mise run build-app-native` | 0 | pass — `synvelis-native` binary link 成功。`CARGO_BUILD_JOBS=4` 付き |
|||| `mise run check-headless-deps` | 0 | pass — "no GUI framework deps in 12 headless crates" |

### MW2 test 写像

新規 3 test が契約を固定（`library_browser.rs` 25 件・
`library_native_mount.rs` default lane 11 件 / uitest
lane 13 件）:

- `spec_projects_ledger_jobs_for_non_spawning_view`
  （`library_browser.rs`、default/uitest 両 lane）—
  view1 が gated import を `materializing` で park
  した状態で、spawn していない view2 の `syn.library.
  view` spec が同一 ledger row（`kind=import-submit`・
  `state=running`・`stage=materializing`・`progress=
  "3/5 materializing"`・`terminal="—"`・`view`=ledger
  view）と `{"job_key":…}` params の cancel button を
  持つ。view2 の `state.import` は `idle` のまま。
  spec params merge の `import.cancel` が
  `cancel-requested` → `done`/`cancelled
  resumable=true` に収束し、両 spec が terminal row を
  投影（done は cancel button 無し）・view2 import
  surface `idle`・view1 `cancelled` を assert。
- `two_windows_observe_same_job_and_cancel_cross_view`
  （`library_native_mount.rs`、default/uitest 両
  lane）— 2 view・2 `NativeShell`+`FakeDriver`
  window・provider/locator 分離（`PROVIDER_TAG`/
  `PROVIDER_TAG_B`・`loc-a`/`loc-b`）。view A の gated
  import submit 後、両 window の refresh 済み spec が
  byte-identical な job row と等しい cancel params を
  持つ。view B の `library_intent` で `import.cancel`
  が `result_ok`、terminal spec push が両 mount で
  `done`/`cancelled resumable=true`・cancel button
  消滅。view-local 隔離（provider selection・
  locator containment・import surface）も assert。
- `uitest_adapter_pushes_job_projection_to_all_
  library_mounts`（`library_native_mount.rs`、
  `#[cfg(feature="uitest")]`）— `SynvelisTestApp` +
  2 `PendingMount`（`MountSpec::Library`）の `push_
  spec` 記録で、win_a submit → Tick drain → 両
  mount の最新 push が running job row を持つまで
  bounded wait → win_b の push spec params で
  cancel → 両 mount の terminal push を bounded
  wait。event 駆動は production と同じ
  `driver.inject`+`driver.pump` 経路（`on_event`
  直叩きは FakeDriver Ready bookkeeping を bypass
  し `post_event` が backlog に滞留する — 本 test
  の初回失敗原因として記録）。

### NotRun（本 slice・正直記録）

- GUI-L2・実 OS window・実 GPUI mount 描画・実
  provider/network/credential・v5 real-data —
  #114/#91/#86 deferred。headless の Pass を実 GUI
  受入に昇格しない。
- `run-app-native`/`sv_os_real` interactive lane —
  Coordinator gate（POLICIES.md: 実機・対話 lane は
  本 slice の検証対象外）。
- `test-full`/`verify-full` 等 Daily Full CI 委譲
  lane・`*-msrv` 系。
- 汎用 `job.cancel` wire・ledger 永続化/recovery —
  synvelis#643 系の別 slice。

### Known limitation / residual finding（本 slice・正直記録）

- jobs panel は `ViewSpec` の静的投影で、progress の
  視覚的 refresh（アニメーション・virtual scroll）は
  driver 側の責務 — 本 slice は投影の存在と
  determinism のみを固定する。
- spec cell の progress/terminal は compact label で、
  typed terminal の全文は `syn.library.jobs` wire が
  正本 — spec を第二の ledger wire にしない設計判断
  （impl doc `docs/impl/ir/alib-05-mw2-job-projection.md`
  参照）。

## ALIB-CACHE-UX-1 catalog cache lane（2026-12-13、追記）

Slice: ALIB-03（synvelis#87）実装済みの `LibraryCache`
を Browser/Import UX の catalog browse/search 経路へ接続
する consumer wiring（synvelis#89）。`LibraryBackend.
cache: Option<Arc<LibraryCache>>` → `LibraryViewModel`
dispatch、`CatalogFetchMode::{Normal,ForceRefresh}` に
よる `browse.refresh` revalidation 意味保持、provider
identity の canonical-root sha2 導出、credential resolver
交換時の principal retire、`SYNVELIS_LIBRARY_CACHE_DIR`
env による native composition（unset/open 失敗は direct
fallback）。HEADLESS ONLY — 実 GPUI mount（#114）・実
provider/network/credential（#91）・v5 real-data（#86）
は対象外。

### Environment

||| Field | Value |
||| --- | --- |
||| Synvelis commit | `d5725f2d`（branch `scarecrow173/sv89-cache-ux1` base = origin/main HEAD）+ this change set |
||| OS | Windows (win32), NTFS |
||| Toolchain | rustc 1.99.1（mise managed; CI pin 1.99.0 in mise.ci.toml）。MSRV lane は rust 1.89.0 |
||| Cargo.lock Ruviform SHA | 変更なし（新規外部依存なし — `sha2` は synvelis-app 既存依存） |
||| Provider / Cache | scripted in-memory `FakeProvider`（call counter + scripted fault 注入追加）・temp-dir `LibraryCache`（`app_with_cache` helper）。`SYNVELIS_LIBRARY_CACHE_DIR` composition は `synvelis-native` bin の code path として実装・headless test は `LibraryBackend.cache` 直接 bind で同一 dispatch を検証。network/credential/実データ不使用 |

### Commands run (canonical = mise)

||| Command | Exit | Result |
||| --- | --- | --- |
||| `mise run fmt-check` | 0 | pass（初回は新規コードの format 差分で fail → `mise run fmt` で修正後 green） |
||| `mise run check synvelis-library` | 0 | pass |
||| `mise run lint synvelis-library` | 0 | pass（warning 0） |
||| `mise run test synvelis-library` | 0 | pass — 全 suite green。`tests/cache.rs` に forced revalidation 3 test 追加（`catalog_force_refresh_rewalks_within_ttl`/`_never_bumps_generation_or_loses_fallback`/`_mode_ignores_cursor_continuation`） |
||| `mise run check synvelis-workspace` | 0 | pass |
||| `mise run lint synvelis-workspace` | 0 | pass（warning 0） |
||| `mise run test synvelis-workspace` | 0 | pass — 全 suite green。`library_ui` unit に cache dispatch 2 test 追加 |
||| `mise run check synvelis-app` | 0 | pass |
||| `mise run lint synvelis-app` | 0 | pass（warning 0） |
||| `mise run test synvelis-app` | 0 | pass — 全 suite green（97 test binaries）。`tests/library_cache.rs` 新規 10/10、`library_browser` 25/25、`credential_resolver` 等の既存 suite は `cache: None` で現行 direct 経路を維持。`CARGO_BUILD_JOBS=4` 付き |
||| `mise run check-app-native` | 0 | pass（`--features native --all-targets`。`proc-macro-error2` future-incompat は既存依存由来） |
||| `mise run lint-app-native` | 0 | pass |
||| `mise run build-app-native` | 0 | pass — `synvelis-native` binary link 成功（derived provider id + `SYNVELIS_LIBRARY_CACHE_DIR` composition を含む）。`CARGO_BUILD_JOBS=4` 付き |
||| `mise run check-app-uitest` | 0 | pass（`--features uitest`） |
||| `mise run lint-app-uitest` | 0 | pass |
||| `mise run test-app-uitest` | 0 | pass — `library_cache` 10/10・`library_browser` 25/25・`library_native_mount` 13/13（uitest-gated 含む）。`CARGO_BUILD_JOBS=4` 付き |
||| `mise run check-headless-deps` | 0 | pass — "no GUI framework deps in 12 headless crates" |
||| `mise exec -- cargo test --locked -p synvelis-library -p synvelis-workspace -p synvelis-app rt_` | 0 | pass — 対象 3 package の `rt_` filter suite 全 green（`rt_cache`/`rt_queue_is_bounded`/`rt_vcsw_fault_06`/`rt_job` 系を含む。workspace 全体 lane は Daily Full CI 委譲のため package scope で実施） |
||| `mise exec rust@1.89.0 -- cargo test --locked -p synvelis-library -p synvelis-workspace -p synvelis-app` | 0 | pass — MSRV 1.89.0 で対象 3 package 全 suite green（166 test-result 全 ok・0 failed。`library_cache` 10/10 含む）。workspace 全体 MSRV は Daily Full CI 委譲のため package scope で実施 |

### Cache lane test 写像（scout headless case → 証拠）

- fresh hit で provider call 不増 →
  `fresh_hit_serves_index_without_provider_walk`
  （`library_cache.rs`: browse/search call counter 不変・
  `search.clear` Normal re-list も walk しない）+
  `catalog_cache_hit_skips_walk_and_refresh_rewalks`
  （`library_ui.rs` unit）+
  `catalog_force_refresh_rewalks_within_ttl`（library:
  TTL 内 fresh-hit は provider call 0）。
- forced refresh で TTL 内 walk →
  `forced_refresh_rewalks_within_ttl`（`library_cache.rs`:
  `browse.refresh` が browse/search 双方の index を
  re-walk）+ `catalog_force_refresh_rewalks_within_ttl`
  （library）。
- offline で `OfflineCached` aged snapshot →
  `offline_refresh_serves_offline_cached_snapshot`
  （`library_cache.rs`: expired index + provider Offline
  で coverage `offline-cached`・entries 温存・fault 無し）
  + `catalog_force_refresh_never_bumps_generation_or_loses_
  fallback`（library: generation 不変で fallback 保持）。
- transient で `Stale` →
  `transient_refresh_serves_stale_snapshot`
  （`library_cache.rs`: coverage `stale`）。
- permission/auth は typed fault 非 collapse →
  `denied_refresh_is_typed_fault_and_retires_index`
  （`library_cache.rs`: `permission-denied`/`auth-expired`
  が snapshot lane に落ちず typed fault・cache entry
  retire）。
- cache なし現行維持 →
  `uncached_backend_preserves_direct_browse`
  （`library_cache.rs`: `cache: None` で全 listing が
  provider へ届く）+ 既存全 suite が `cache: None`
  backend で green。
- root 変更で cache key 変更 → `provider_id_for_root`
  unit tests（`library_provider.rs`: distinct root →
  distinct id・canonical spelling 収束・legacy 固定
  `ProviderId::new(1)` 非再利用）+
  `provider_switch_isolates_cache_keys`（`library_cache.rs`:
  provider id 別 key 分離で他 root の index を serve
  しない）。
- credential replacement で principal retire →
  `credential_replacement_retires_principal_catalog`
  （`library_cache.rs`: `set_credential_resolver` で
  catalog_entries 0・次 Normal fetch が re-walk）+
  `catalog_credential_change_invalidates`（library 既存）。
- project reload rebind 後も cache handle 生存 →
  `project_reload_rebind_keeps_cache_handle`
  （`library_cache.rs`: `project.new` 後の新 view が
  同一 `Arc<LibraryCache>` の fresh index を hit）。
- cursor continuation は refresh しない →
  `cursor_continuation_serves_from_index_without_provider_
  walk`（`library_cache.rs`: 66 entry index の
  `browse.more` が provider call を増やさない）+
  `catalog_force_refresh_mode_ignores_cursor_continuation`
  （library）。
- `ProjectAssetsProvider` cache bypass →
  `catalog_cache_exempts_project_assets_provider`
  （`library_ui.rs` unit: cache bound でも direct path）。

### NotRun（本 slice・正直記録）

- GUI-L2・実 OS window・実 GPUI mount 描画・実
  provider/network/credential・v5 real-data —
  #114/#91/#86 deferred。headless の Pass を実 GUI
  受入に昇格しない。
- `run-app-native`/`sv_os_real` interactive lane —
  Coordinator gate（POLICIES.md: 実機・対話 lane は
  本 slice の検証対象外）。
- `SYNVELIS_LIBRARY_CACHE_DIR` の実 env 経路での
  native window 動作 — composition code path は
  `build-app-native` で compile/link 済み、env bind
  の実機確認は interactive lane（Coordinator gate）。
- preview byte の `LibraryCache` 経由 — ALIB-03/#87
  領域の deferred（NON-GOAL）。
- workspace 全体 `test-msrv`/`test-rt` canonical
  lane・`test-full`/`verify-full` — Daily Full CI 委譲
  （POLICIES §5）。対象 3 package scope で実施済み。

### Known limitation / residual finding（本 slice・正直記録）

- credential epoch は in-memory — app 終了中の credential
  変更は次回起動の resolver attach まで検知しない
  （OS credential store の version 追跡は #91 scope）。
- `set_backend` は既存 materialized model へ cache を
  propagate しない（registry と同じ lifetime 規則 —
  doc comment 明記）。`project.new`/`open` の rebind は
  `LibraryViews` を作り直すため新 model が backend の
  cache を拾う（`project_reload_rebind_keeps_cache_
  handle` で固定）。
- live provider の catalog generation は
  `CatalogGeneration(0)` 固定 — caller-visible revision
  を持たない provider では freshness を TTL +
  ForceRefresh が所有する設計。revision pin を持つ
  provider kind（将来の ProjectAssets generation
  ownership）が現れたら key に実 revision を載せる
  拡張点。
- cache open 失敗は typed diagnostic（stderr +
  `tracing::error`）を残して direct fallback —
  browse を不可用にしない設計判断（impl doc 参照）。

## ALIB-05 targeted import recovery lane（2026-12-13、追記）

Slice: synvelis#89 interrupted-import recovery。durable manifest
だけが残った import を explicit `import_id` で回収するため、
`synvelis-library` に strict recovery-read API を追加し、
workspace/app の retry/rebase・job ledger・sv646 pending-commit
復元をその API に接続した。review 指摘を受けて、manifest 消費
境界でも同じ strict validation を実行し、commit/reuse receipt
前に参照 blob bytes を digest/byte length で再検証する。object
identity は provider-opaque で digest evidence に再解釈せず、
pin・fetch claims・fetch receipt の exact equality だけを強制
する。`AppliedImport` は schema v18 で元の commit revision を
`Option` として記録し、legacy row は unknown/null を返す。
manifestless replay は blob bytes を verify し、missing blob は
staged bytes から repair して再検証し、bitrot は成功 receipt に
しない。`import.rebase` は same ledger key が non-Done の間
`in-flight` で拒否し、restored job の resumability は lenient row
presence ではなく strict read 成功にだけ依存する。worker
auto-resume、real process kill、実 GUI、実 provider/network/
credential、v5 real-data は対象外。

### Environment

| Field | Value |
| --- | --- |
| Synvelis commit | `b1ef50697806a396f6bd54f3583f54d6cba71a3c`（branch `scarecrow173/sv89-import-recovery` merge-base = branch 作成時 origin/main）+ this change set |
| OS | Windows (win32), NTFS |
| Toolchain | rustc 1.99.0（mise managed）、MSRV lane は rustc 1.89.0 |
| Cargo.lock Ruviform SHA | `60519d022002566c737d53eb7994baef61b3cd4f`（変更なし） |
| Project schema | `SCHEMA_VERSION = 18`（`AppliedImport.commit_revision: Option<u64>` 追加。pre-v18 row は `None`） |
| Provider / Import ports | scripted in-memory `FakeProvider` + `Gate`/`FailOnce`/`Counting` publisher fixtures、temp-dir `ImportStore` + `LocalBlobDir` + `StagedBlobPublisher`。network/credential/実データ不使用 |

### Commands run (canonical = mise)

| Command | Exit | Result |
| --- | --- | --- |
| `mise run fmt-check` | 0 | pass — 422 target roots、2 rustfmt batches |
| `mise run check synvelis-library` | 0 | pass |
| `mise run lint synvelis-library` | 0 | pass（warning 0） |
| `mise run test synvelis-library` | 0 | pass — 382 passed / 0 failed / 1 ignored。strict recovery-read、pin relationship、Published manifest substitution、blob bitrot、live object-identity mismatch、committed-staging GC replay regression を含む |
| `mise run check synvelis-project` | 0 | pass |
| `mise run lint synvelis-project` | 0 | pass（warning 0） |
| `mise run test synvelis-project` | 0 | pass — 826 passed / 0 failed / 3 ignored。schema v18 / pre-v18 `AppliedImport.commit_revision` migration assertion を含む |
| `mise run check synvelis-player` | 0 | pass |
| `mise run lint synvelis-player` | 0 | pass（warning 0） |
| `mise run test synvelis-player` | 0 | pass — 402 passed / 0 failed / 13 ignored。`verified_import` 8/8 を含む |
| `mise run check synvelis-workspace` | 0 | pass |
| `mise run lint synvelis-workspace` | 0 | pass（warning 0） |
| `mise run test synvelis-workspace` | 0 | pass — 554 passed / 0 failed / 1 ignored |
| `mise run check synvelis-app` | 0 | pass |
| `mise run lint synvelis-app` | 0 | pass（warning 0） |
| `mise run test synvelis-app` | 0 | pass — 641 passed / 0 failed / 58 ignored。`sv89_manifest_recovery` 11/11・`sv646_pending_commit_replay` 5/5 を含む |
| `mise run test synvelis-app --test sv89_manifest_recovery` | 0 | pass — focused acceptance 11 passed / 0 failed（最終ソースで再確認） |
| `mise run check-app-native` | 0 | pass（`proc-macro-error2` future-incompat は既存依存由来） |
| `mise run lint-app-native` | 0 | pass |
| `mise run build-app-native` | 0 | pass — `synvelis-native` link 成功。`CARGO_BUILD_JOBS=4` |
| `mise run check-app-uitest` | 0 | pass |
| `mise run lint-app-uitest` | 0 | pass |
| `mise run test-app-uitest` | 0 | pass — 650 passed / 0 failed / 58 ignored（100 test-result lines）。`sv89_manifest_recovery` 11/11・`sv646_pending_commit_replay` 5/5・`library_native_mount` 13/13・`library_browser` 25/25・`library_cache` 10/10。`CARGO_BUILD_JOBS=4` |
| `mise run check-headless-deps` | 0 | pass — "no GUI framework deps in 12 headless crates" |
| `mise exec -- cargo test --locked -p synvelis-library -p synvelis-workspace -p synvelis-app rt_` | 0 | pass — package-scoped `rt_` filterで 93 passed / 0 failed / 14 ignored。workspace 全体 lane は Daily Full CI 委譲 |
| `CARGO_TARGET_DIR=target/msrv mise exec rust@1.89.0 -- cargo test --locked -p synvelis-library -p synvelis-workspace -p synvelis-app` | 0 | pass — MSRV 1.89.0 で 1577 passed / 0 failed / 60 ignored（167 test-result lines）。`sv89_manifest_recovery` 11/11・`sv646_pending_commit_replay` 5/5 を含む。workspace 全体 lane は Daily Full CI 委譲 |
| `mise exec -- prek run --all-files` | 0 | pass — 全 hook green。`git diff --check` clean |

### Targeted recovery test 写像（acceptance case → 証拠）

- publish 中断 → explicit retry で 1 commit・no re-pin/no reopen →
  `publish_interruption_targeted_retry_recovers_once_without_repin`。
- sidecar 欠落で `job:null`、untargeted malformed、targeted retry
  収束 → `manifest_without_sidecar_job_is_job_null_and_targeted_retry_converges`。
- stale reopen → targeted rebase → targeted retry で 1 commit →
  `stale_reopen_targeted_rebase_then_retry_commits_once`。
- restored `cancelled{resumable:true}` → explicit retry 許可 →
  `restored_resumable_cancelled_import_accepts_explicit_targeted_retry`。
- missing/corrupt/foreign-id/unknown-format → typed failure・
  receipt/commit 捏造なし →
  `invalid_recovery_manifests_fail_typed_without_receipt_or_commit` と
  library strict-read taxonomy test。
- provider missing → typed `unknown-provider`・fallback なし →
  `missing_pin_provider_is_unknown_provider_without_fallback`。
- same key in-flight → dedup・worker/publisher 重複なし →
  `same_key_targeted_retry_dedups_in_flight_without_duplicate_worker`。
- same key non-Done の rebase rejection → worker の古い manifest
  copy が受理済み rebase を上書きしない →
  `inflight_rebase_is_rejected_and_post_done_rebase_still_converges`。
- corrupt manifest を持つ restored non-commit/commit-pending job は
  resumable を主張しない →
  `restored_noncommit_job_with_corrupt_manifest_is_not_resumable` と
  `restored_commit_pending_job_with_corrupt_manifest_is_not_resumable`。
- already-applied → idempotent reuse のみ。unrelated edit 後でも
  schema v18 row の reused receipt revision は記録済みの元の commit
  revision、legacy row では unknown/null →
  `already_applied_targeted_retry_only_reuses_receipt` と library
  `replay_same_import_is_idempotent` /
  `pre_v18_applied_import_migrates_to_unknown_revision_and_replay_stays_honest`。
- validated intent 再構成・target round-trip・reserved ids/digest
  evidence → `recovery_read_returns_the_validated_manifest_intent`。
- pin digest hint/content-hash proof/expected size と measured
  digest/byte length の矛盾 →
  `recovery_read_rejects_pin_digest_and_size_mismatches`。object
  identity は opaque contract どおり digest evidence にしない。
  unknown field は fail-closed に corrupt とする strict-read
  regression を含む。
- valid な別 store blob を指す Published manifest substitution →
  strict read と pipeline 消費の両方で reject・no commit →
  `published_manifest_cannot_substitute_another_valid_blob`。
- Published blob bitrot → commit 前 byte re-verify が
  `IntegrityMismatch`・no commit →
  `published_blob_bitrot_is_reverified_before_commit`。
- live fetch object identity mismatch → first import は typed
  `IntegrityMismatch` で停止し staged bytes/project mutation を
  作らない → `first_import_rejects_provider_object_identity_mismatch`。
- committed staging GC 後の manifestless replay → existing blob を
  byte verify して reuse、missing blob を repair して reuse receipt、
  bitrot を reject →
  `manifestless_replay_after_gc_reuses_verified_blob_and_recorded_revision` /
  `manifestless_replay_after_gc_repairs_missing_blob_before_reuse_receipt` /
  `manifestless_replay_after_gc_rejects_bitrotted_blob`。

### NotRun（本 slice・正直記録）

- `run-app-native`/`sv_os_real` interactive lane — Coordinator
  gate。実 OS window/実 GPUI mount は #114 deferred。
- real process kill による app-level recovery 受入。本 lane は
  store/session reassembly のみで、canonical library suite 既存の
  subprocess crash regression を本 slice の受入に昇格しない。
- 実 provider/network/credential・v5 real-data — #91/#86
  deferred。
- queued/running/cancel-requested worker の auto-resume —
  sv646 が明示的に scope 外とした境界を維持。
- workspace 全体 `test-rt`/`test-msrv`/`test-full`/`verify-full`
  — Daily Full CI 委譲。対象 3 package scope で実施済み。

### Known limitation / residual finding（本 slice・正直記録）

- strict reader は manifest identity・format・stage/digest/
  publish evidence・pin が提供する digest/size consistency を検証
  するが、reader 自身は blob byte を読まない。`object_identity`
  は provider-opaque であり、sha256 形でも digest evidence へ
  再解釈しない。`import_verified` は消費する exact manifest copy
  に同じ strict validation を適用し、commit/reuse receipt 前に
  参照 blob bytes を digest/byte length で再検証する。この digest
  evidence が検出するのは manifest 内部の不一致と blob bytes の
  mismatch であり、manifest の真正性ではない。manifest は mutable
  な recovery authority なので、digest/size/object identity を
  含む全体を内部矛盾なく書き換えた改ざんは区別できない。byte
  verification は「参照 blob がその manifest の claim と一致する」
  ことだけを示す。
- byte verification の cost は retry/commit ごとに O(blob size)。
  Published+ resume・already-applied reuse・missing blob repair
  後の確認で参照 blob を再読する。stat-only 短絡は integrity
  boundary を満たさないため採用しない。
- `ImportManifest` は `deny_unknown_fields`。additive layout 変更を
  黙って落とすと recovery evidence が失われるため fail-closed を
  選び、additive 変更は `format_version` を上げる契約にした。
- `LibraryViewModel::apply` の bare model API は job ledger を
  参照できず、direct caller は in-flight rebase rejection を単独
  では強制しない。生産経路では app op boundary が same-key
  non-Done を拒否してから dispatch する。direct API は test または
  同等の exclusion を持つ caller に限定すると docs/rustdoc に
  明記した。
- `syn.library.imports` の `recovery` metadata は actionability
  projection であり、実行権威ではない。実際の retry/rebase は
  consumer が explicit `import_id` を渡したときだけ strict read
  を再実行する。ViewSpec generic retry button は legacy
  untargeted action のまま残し、target 推測を追加していない。
- sidecar は save 時点の投影である。last save 後に開始した job
  は `job:null` と表示されるが、データを補完せず targeted
  retry に委ねる設計である。

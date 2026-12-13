# Acceptance Ledger — synvelis#89 ALIB-05 Browser/Import UX headless slice

Date: 2026-11-15. Slice: ALIB-05/ALIB-UX-H — Asset Library
Browser/Import UX の headless view-model + `syn.library.*`
op surface + driver-neutral `ViewSpec` projection
（`crates/synvelis-workspace/src/library_ui.rs` +
`synvelis-app` op 配線）。Issue #89 の UX 受入行を
`library_browser.rs` の 16 integration test・
`library_ui.rs` の 14 unit test・doc chain に写像した
監査台帳。

**実 GPUI mount・実 provider/network/credential・v5
real-data import・OS/IME/accessibility は一切実行して
いない。** headless の Pass を実 GUI/実 provider/実
データの Pass に昇格しない。それらは synvelis#114・
#91・#86（および provider 各 Issue）が Owner。

対象 Issue: https://github.com/scarecrow173/synvelis/issues/89
（OPEN・`Refs` のみ・Close しない）。

## 計測環境

| 項目 | 値 |
| --- | --- |
| Synvelis SHA | `7bedcbaa44cae7f496adf59452846324f5d94da0`（branch `scarecrow173/sv89-alib05-browser` の base = origin/main HEAD）+ 本 change set（未 commit） |
| Ruviform resolved SHA | `ac10a2f7761c08db73aebd861c0a5c1f53f269b7`（`Cargo.lock` git dep・本 change set で rev 変更なし。`synvelis-workspace` → `synvelis-library` の dep edge 追加のみ） |
| OS / CPU / FS | Windows（win32）/ NTFS |
| Toolchain | rustc 1.99.1（`58cf8f9c3`、mise 管理。CI pin は `mise.ci.toml` の 1.99.0） |
| Schema | `SCHEMA_VERSION = 14`（synvelis-project） |
| Device + Plugin + Provider | なし（headless — provider は scripted in-memory `FakeProvider`、import ports は temp-dir `ImportStore` + `LocalBlobDir` + `StagedBlobPublisher`。network/credential/実データ不使用） |

## 判定語彙

- **Pass-measured (headless)**: `mise run test
  synvelis-workspace` および `mise exec -- cargo test -p
  synvelis-app --test library_browser` が当該 change set
  で green だった test の存在を確認したことのみを意味する。
- **NotRun**: 実 OS/実 GUI/実 provider/実 network/実
  credential/実データ/実 device — 本 slice で実行して
  いない部分。
- **Unsupported / NotImplemented**: provider capability
  が持たない操作は typed `Unsupported`/`unsupported-
  capability` として表現される設計上の非対応。捏造して
  いない。

## 受入行 → 証拠写像

### Browse / coverage / capability（AL-R-03/04/05、AC-2/8/9/10）

| 受入行 | 要件 | 証拠（test / doc） | 判定 |
| --- | --- | --- | --- |
| AL-R-03 | metadata-first paging・opaque cursor・未選択本体の全量同期なし | `browse_pages_and_typed_states`（`page_limit=64` の page 投影・`next_cursor` 保持）、`browse_pages_and_cursor_invalid`（cursor 尽き後は `Malformed` fault・捏造 page なし） | Pass-measured (headless)。実 provider の cursor 意味論（Git/WebDAV/実 index）は NotRun（#88/#90/#91） |
| AL-R-04 | No Results/Partial/Offline/Stale/Unsupported/IndexIncomplete/権限不足の typed 区別・検索非対応は empty でなく Unsupported | `browse_complete_empty_is_not_failure`（真の 0 件は `coverage:"complete"` で fault ではない）、`unsupported_search_is_typed_not_empty`・`unsupported_capabilities_stay_typed`（`unsupported-capability`/`PinUiState::Unsupported`/`PreviewUiState::Failed` が typed で残る）、`stat_preserves_availability_distinctions`（`Offline`/`Missing{detail}` 区別）、`entry_wire_preserves_observation_and_availability_tags`（`Stale{reason}`/`Unknown{reason}`/`Unavailable{reason}` が wire で保持） | Pass-measured (headless)。実 index-incomplete/unauthorized/offline の provider 実挙動は NotRun（#87/#91） |
| AL-R-05 | metadata 不明は「不明」・preview は必要 byte 量と provider 制約を踏まえ取得 | `preview_plan_consent_and_fetch_ready`（size 不明 → `consent-required` gate・`over-budget` 拒否）、`search_stat_pin_and_preview_flow`（plan→fetch の consent 経路） | Pass-measured (headless)。実 preview byte decode・`LibraryCache` 経由 preview は NotRun（#87 領域） |
| AC-9 | provider capability を UI へ正しく返す | `open_view_projects_providers_state_and_spec`（`ProviderCapabilities` が `supported`/`unsupported{reason}`/`PinCapability` tag・`access` mode として serialize）、`unsupported_capabilities_stay_typed` | Pass-measured (headless)。Git ホスト API vs 汎用 Git・WebDAV の実 capability 差は provider gate（#88/#90） |

### Pin / preview / drag（AL-R-06/08 の UX 面、AL-R-16 要素）

| 受入行 | 要件 | 証拠 | 判定 |
| --- | --- | --- | --- |
| AL-R-06/08（UX 面） | pin は typed evidence であり project write ではない | `pin_unsupported_and_supported`（`Pinned{proof:"immutable-object"}`/`Unsupported`）、`search_stat_pin_and_preview_flow`（pin 後も project revision 不変） | Pass-measured (headless)。Git ref→固定 Commit/Tree/blob・LFS pointer≠実 Byte・WebDAV strong ETag/`If-Match`/412→`SourceChanged` の実 semantics は NotRun（#88/#90/#331） |
| preview ≠ import | preview `Ready` は unverified observation で import job/`CommittedLive`/revision を生まない | `preview_plan_consent_and_fetch_ready`・`search_stat_pin_and_preview_flow`（fetch `Ready` 後も `import.state=="idle"`・revision 不変） | Pass-measured (headless) |
| AL-R-16 drag 条項 | pending drag/drop ghost は verified import+commit 前に Project Asset/Source/Clip record を作らない | `drag_ghost_never_mutates`・`drag_ghost_never_mutates_project`（`Ghost{locator,display_name}` のみ・revision 不変・drop で `Idle`） | Pass-measured (headless)。実 window 上の ghost 描画・drop target 配線は NotRun（#114） |

### Import（AL-R-10/11、AC-4 の UX 面）

| 受入行 | 要件 | 証拠 | 判定 |
| --- | --- | --- | --- |
| AL-R-10 | `ImportIntent{import_id, expected_project_revision, source: PinnedAssetRef, target}`・submit 前の明示 pin・同一 import_id replay 冪等 | `import_commits_live_and_replays_idempotently`（`CommittedLive` receipt: import_id/asset_id/source_id/content_digest/byte_len/`reused:false` → 同一 replay で `reused:true`・二重 commit なし）、`import_committed_live_with_receipt`（unit — fake の `open_pinned` 非対応を typed failure で確認し `CommittedLive` を捏造しない） | Pass-measured (headless)。bounded streaming/SHA-256/staged readback/atomic publish/manifest-receipt recovery の内部正しさは `import_verified`（ALIB-02/#86）の責務であり本 slice はその呼出経路のみ検証 |
| AL-R-11 | `CommittedLive` ≠ saved HEAD・`StaleRevision`→rebase→retry・`Failed`/`Cancelled` typed | `CommittedLive` receipt が revision・digest を持ち save 状態を主張しないことは上記 test で固定。`import_stale_revision_rebase_retry_recovers`（`StaleRevision{import_id,expected,actual}` → `import.rebase` → `import.retry` で commit 回復・`import_id` 不一致 rebase は `malformed`）、`provider_switch_scopes_import_surface`（provider 切替で pending intent 破棄・`CommittedLive` receipt は project truth として残存）、`library_backend_survives_project_new`（`project.new` 後の backend 再 bind） | Pass-measured (headless) |
| import 境界 | import services 未 bind・provider fetch 非対応は typed で project 不変 | `import_without_backend_or_fetch_is_typed`（ports 無し → `malformed` fault・revision 不変、`open_pinned` 非対応 → typed fault で `committed-live` を名乗らない） | Pass-measured (headless) |

### AL-R-16 UX 統合要素の写像

| AL-R-16 要素 | 証拠 | 判定 |
| --- | --- | --- |
| source/provider selector | `open_view_projects_providers_state_and_spec`（catalog + capability 表示）、`provider_switch_invalidates_bound_state`（未知 provider は `unknown-provider` fault・現 provider 保持） | Pass-measured (headless) |
| catalog/list + coverage badge | `browse_pages_and_typed_states`（`coverage` tag + entries + `next_cursor`） | Pass-measured (headless) |
| search/filter（capability-aware） | `unsupported_capabilities_stay_typed`・`search_stat_pin_and_preview_flow`（provider-side search が listing を置換・`search.clear` で復帰） | Pass-measured (headless)。filter UI の実描画は NotRun（#114） |
| revision selector | pin の `proof`/`object`/`expected_size` が revision identity を運ぶ（`pin_unsupported_and_supported`）。独立した revision-history selector は provider 側 capability（#88/#90）依存 | 部分 — pin evidence は Pass-measured (headless)、selector 要素自体は NotRun |
| metadata inspector | `entry.select`→`entry.stat` で `StatWire{availability,facts,provenance}`（`search_stat_pin_and_preview_flow`・`stat_preserves_availability_distinctions`）。unknown metadata は `EntryFacts::all_unknown` のまま「不明」 | Pass-measured (headless) |
| preview affordance | `preview.plan`/`preview.fetch`/`preview.cancel` → `PlanReady{bounded|consent-required|over-budget}`/`Ready`/`Cancelled`/`Failed` | Pass-measured (headless) |
| selected/pinned intent + import progress | `state.pin`/`state.import`/`state.preview`/`state.drag` が typed surface state として `syn.library.view` に投影（`open_view_projects_providers_state_and_spec`） | Pass-measured (headless)。progress bar 等の実描画は NotRun（#114） |
| cancel/conflict/retry/recovery | `preview.cancel`→`Cancelled`（`preview_cancel_is_typed`・`preview_cancel_does_not_poison_later_plan` — cancel token は fetch 専用で後続 plan を汚染しない）。import の `Failed{reason}`/`Cancelled`/`StaleRevision`→rebase→retry は `import_stale_revision_rebase_retry_recovers` で計測。`import.cancel` action は本 slice に存在しない（同期 op のため mid-flight cancel は preview のみ） | Pass-measured (headless) |
| offline/permission message | `LibraryReason` の `offline`/`permission-denied`/`auth-expired`/`unsupported-capability` が `state.fault`/`PinUiState`/`PreviewUiState`/`ImportUiState` に typed 着地（`malformed_and_implicit_actions_are_typed`・`unsupported_capabilities_stay_typed`）。実 offline/credential revoke の provider 応答は NotRun（#91） | Pass-measured (headless)（typed 経路）・実挙動 NotRun |

### View/op surface・lifecycle

| 受入行 | 要件 | 証拠 | 判定 |
| --- | --- | --- | --- |
| op surface | `syn.library.providers`/`visual`/`view`/`action` が `sys.capabilities` と `UiRuntime::dispatch_op` 経路で応答 | `ops_registered_and_dispatch_through_runtime` | Pass-measured (headless) |
| view lifecycle | open が `ViewType::AssetLibrary` を adopt・close が共有 teardown で model ごと除去・wrong-kind/未登録 view は `invalid_params` | `open_view_projects_providers_state_and_spec`・`close_removes_view_and_model`・`view_rejects_unregistered_and_wrong_kind` | Pass-measured (headless) |
| unbound backend | provider catalog を捏造しない — `providers` は空 list・view/action op は `unavailable` | `unbound_backend_is_typed_not_fabricated` | Pass-measured (headless) |
| deterministic ViewSpec | 同一 `(model,state)` で同一 serialization・`library.*` stable key | `open_view_projects_providers_state_and_spec`（spec1==spec2・`library.providers`/`library.browse` 含有）・`providers_and_select_roundtrip`（unit） | Pass-measured (headless) |
| 明示 target | mutating action は locator を明示・ambient selection を暗黙 target にしない | `malformed_and_implicit_actions_are_typed`（ports 無し import.submit は `malformed`）。`preview.fetch` の `locator` は必須 field — selection fallback は存在しない | Pass-measured (headless) |

### AL-R-17 / AC-11/13/15（UX 消費側の残り）

| 受入行 | 要件 | 証拠 | 判定 |
| --- | --- | --- | --- |
| AL-R-17/AC-11 | 特定 revision import 後 network 切断でも Project 再生に必要 data が残る（copy into Project 既定） | `import_commits_live_and_replays_idempotently` は verified bytes が `LocalBlobDir` 経由で project commit されることを headless で確認。offline playback・実 blob 永続化は #86/#87 の責務 | 部分 Pass-measured (headless) — commit 経路のみ。実 offline playback は NotRun |
| AC-13 | source 更新後も既 Import Asset は勝手に差し替わらず来歴・更新候補を確認可能 | `StatWire.provenance`/`BrowseEntryWire` が `ProvenanceRecord`/`Availability` を typed 保持（`stat_preserves_availability_distinctions`）。update-availability diff UI は #97 領域 | 部分 Pass-measured (headless) — provenance typed 保持のみ。更新候補提示 UI は NotRun |
| AC-15 | VCS 未接続でも local 素材 import・通常 DAW 制作が可能 | provider registry は provider 非依存で、本 slice は登録済み provider なら何でも駆動できることを `FakeProvider`（`ProviderKind::LocalFolder`）で実証。実 local provider 配線は #85/#91 | 部分 Pass-measured (headless) — surface の provider 非依存性のみ。実 local provider は NotRun |

### 非 UX 行（本 slice の対象外 — 正直に NotRun）

| 行 | 内容 | 判定 |
| --- | --- | --- |
| 実 GPUI mount | `ViewSpec`/`LibraryViewState` の実 driver 消費・実 window/IME/accessibility | NotRun（synvelis#114） |
| 実 provider/network/credential | Git/WebDAV/実 server・LFS・ETag semantics・auth revoke・fault matrix 実環境 | NotRun（#88/#90/#331・#91） |
| v5 real-data import | 旧 snapshot 移行データでの import・`inspect_imports` manifest recovery op | NotRun（#86） |
| `syn.library.jobs` ledger | cross-view import job recovery ledger | NotRun（deferred — 別 slice） |
| `CallOutcome::Job` 化 | 長時間 fetch/import の mid-flight cancel・progress | NotRun（deferred — 同期 op は `syn.vcs.*` と同じ discipline） |
| OS-L1/GUI-L2/EXT-L3 | Windows 実機 lane・3OS・実 device | NotRun（POLICIES.md の利用条件成立まで Deferred） |

## 既知の未カバー（正直記録）

- `import.cancel` action は存在しない — 同期 op のため
  import 途中 cancel の UI 経路はなく、`ImportUiState::
  Cancelled` は provider/import 層が返す cancelled の写像
  のみ。job 化 slice で要検討。
- `import.submit` の `Io`/`Corrupt`/`PublishFailed`/
  `JobState` `ImportError` は `Failed{reason:"internal"}`
  に丸められる（`IntegrityMismatch`/`CommitRejected`/
  `PublishIndeterminate`/`Provider`/`StaleRevision`/
  `IntegrityConflict` は typed）— stage manifest の
  `Recoverable` resume 等の細かい typed 回復は
  `syn.library.jobs` slice の責務。

## fixture 補完判定

新規 fixture/test として `crates/synvelis-app/tests/
common/library.rs`（scripted `FakeProvider` +
`app()`/`app_with()`/`app_with_import()`/
`app_with_import_registry()`）と
`crates/synvelis-app/tests/library_browser.rs`（16 test）、
および `library_ui.rs` 内 `#[cfg(test)]`（14 unit test、
`search_mode_survives_refresh_and_more`/
`preview_cancel_does_not_poison_later_plan` regression
含む）を追加。provider は in-memory fake、
import ports は temp-dir の実 `ImportStore`/`LocalBlobDir`/
`StagedBlobPublisher` — headless 成功が real provider/実
データ受入を装わない境界を維持した。

## Doc chain

- spec: `docs/specs/asset-library.md`（既存・AL-R-01〜17）
- design: `docs/designs/asset-library-design.md`（既存）
- umbrella test-spec: `docs/test-specs/asset-library.md`
  （既存・AL-T-R-01〜08）
- test-spec: `docs/test-specs/alib-05-browser-import-ux.md`
  （新規）
- impl record: `docs/impl/ir/alib-05-browser-import-ux.md`
  （新規）
- experiment log: `docs/impl/exp/alib-05-browser-import-ux.md`
  （新規）
- evidence: `evidence/sv89/acceptance-ledger.md`・
  `evidence/sv89/verification.md`（新規）
- index: `docs/impl/ir/README.md`・`docs/test-specs/README.md`
  を再生成。`docs/impl/exp/README.md` は `.jsonl` index のみ
  管理で `.md` exp memo は対象外（cb-01〜09・sv286 と同じ
  扱い）

## ALIB-05 native mount lane（2026-11-24 追記）

`SYNVELIS_ASSET_LIBRARY`/`SYNVELIS_LIBRARY_DIR`/
`SYNVELIS_PROJECT_DIR` の env gate で `synvelis-native` が
実 `LocalFolderProvider`・実 import ports を bind し、
`syn.library.visual{action:"open"}` → `syn.library.view` の
返却 ViewSpec を `ViewHost`/`MountSpec::Library` に verbatim
mount する経路。`library_native_mount.rs` 7 test（uitest
feature で 7 件・default では 6 件）に写像。

**実 OS window/GPU/IME/focus/keyboard・実 network/
credential・v5 real-data import は一切実行していない。**
headless 検証の Pass を実 GUI 受入（#114）に昇格しない。

### 受入行 → 証拠写像（mount lane）

| 受入行 | 要件 | 証拠（test） | 判定 |
| --- | --- | --- | --- |
| wire spec verbatim mount | `syn.library.view` 返却 spec を第二の spec 形へ再解釈せず `ViewHost` に載せる | `library_view_mounts_wire_spec_verbatim`（`host.spec()` が wire spec と一致） | Pass-measured (headless) |
| 実 provider 配線 | `SYNVELIS_LIBRARY_DIR` で実 `LocalFolderProvider` を bind（fake 不使用・製品と同じ provider 種別） | `mounted_view_projects_real_local_folder_state`（browse/stat/pin `conditional-strong`/preview typed 投影） | Pass-measured (headless)。network/credential provider は NotRun（#88/#90/#91） |
| 実 import ports | `SYNVELIS_PROJECT_DIR` で実 `ImportStore`/`LocalBlobDir`/`StagedBlobPublisher` を bind し `import.submit` が commit される | `import_submits_through_real_import_ports`（`committed-live` receipt・blob が project media root に commit） | Pass-measured (headless) |
| project authority 非汚染 | mount/close/browse/pin/preview は revision・engine・transport・project name を汚さない | `mount_lifecycle_and_browse_ops_leave_project_authority_untouched` | Pass-measured (headless) |
| unbound fail-closed | env 未設定/不正 dir で backend unbound のまま typed `unavailable`・session を殺さない | `unbound_backend_ops_answer_typed_unavailable`（`providers` 空 list・view/action `unavailable`・spec 再読み `None`） | Pass-measured (headless) |
| shell lifecycle・refresh | attach→dock_domain 採用→`syn.library.*` dispatch で dirty mark→run loop が `syn.library.view` 再読み→spec 変更時のみ `update_view` push→destroy で pool | `native_shell_attaches_marks_dirty_and_re_reads_library_spec`（`NativeShell`+`FakeDriver`）・`uitest_adapter_pushes_refreshed_library_spec`（uitest gate・同一 semantics） | Pass-measured (headless)。実 OS window lifecycle は NotRun（#114） |
| `synvelis.library` action routing | spec control の Button/TableSelection action を `syn.library.action` へ route・entries table `select{row}`→`entry.select{locator}` 解決・`rvf.ui.command.v1` wire decode admission | `library_command_intent_decodes_and_routes_to_library_action`（Button `entry.pin` params verbatim・entries `select{row}`→`entry.select{locator}`・Result ok・dirty mark）、`library_command_intent_rejects_params_on_non_admitted_target`（非 admission target の params は decode で `invalid_params` reject — admission の狭さ pin） | Pass-measured (headless)。`binding.rs::decode_view_command` の params admission は Coordinator 承認の lease 拡張で追加済み（2026-11-24） |

### 既知の未カバー（mount lane・正直記録）

- ~~`binding.rs` admission~~ — **2026-11-24 解消**:
  `decode_view_command` の params admission に
  `synvelis.library` を追加（Coordinator 承認・lease 拡張・
  別 commit）。`LIBRARY_TARGET` は binding.rs に集約し
  shell.rs は import 側。wire 経路は上記 2 test で
  Pass-measured。
- `mise run fmt`（`cargo fmt --all`）は `os error 206`
  （Windows コマンド長制限・workspace 全 member 単一
  rustfmt 呼出し）で実行不能 — 環境制約で base commit
  でも同一。`cargo fmt --package synvelis-app -- --check`
  で変更全ファイルの準拠を確認済み（verification.md
  参照）。
- 実 OS window・GPU・IME・focus・keyboard — synvelis#114
  へ deferred のまま。

## ALIB-05 import jobs lane（2026-11-25 追記）

`preview.fetch`/`import.submit`/`import.retry` を service
thread の同期実行から job 化した slice。`Service::call` 経路は
`CallOutcome::Job`（ruviform が worker thread と `job`
lifecycle event を所有）、直接 `op_library_action` 経路は app
spawn の worker thread（`DirectJobDrive`）で同じ
`run_plan_job` 本体を実行する。app 所有の
`syn.library.jobs` ledger が cross-view の進行・cancel・
typed terminal を投影し、import の commit は worker 上の
dry-run scratch `ProjectController` が manifest `Published`+
で `pending_commit` に park した後、service thread の
`reconcile_jobs` が本物の controller で replay する
job/commit split。`import.cancel` action が shared cancel
token 経由の cooperative cancel を提供する。
`library_browser.rs` 24 test（既存 16 の job-drain 追随 +
job lane 8 test）・`library_native_mount.rs` 8 test に写像。

**実 OS window・実 provider/network/credential・v5 real-data
import・process 再起動越しの job recovery は一切実行して
いない。** headless の Pass をそれらに昇格しない。

### 受入行 → 証拠写像（jobs lane）

| 受入行 | 要件 | 証拠（test） | 判定 |
| --- | --- | --- | --- |
| job ack・ledger wire 形 | job action は即座に `{job_key,queued:true}` ack、`syn.library.jobs` が `{job_key,kind,view,import_id,state,stage,progress,cancel_requested,pending_commit,runtime_job,epoch,terminal{kind:…}}` を verbatim 投影 | `job_ack_and_ledger_wire_shape` | Pass-measured (headless) |
| `CallOutcome::Job` runtime lane | `Service::call` 経路は ruviform job lane（`{job,label}` ack・`Event::Job`・`job.cancel` 対応）、direct op 経路は app thread で同一 body・同一 ledger | `job_actions_run_through_runtime_job_lane`（`CallOutcome::Job` ack・`rt.poll` の `Event::Job{Finished}`・`syn.library.jobs` reconcile → `committed-live`） | Pass-measured (headless) |
| in-flight dedup | 同一 `ImportId`/key の resubmit は double-register せず `in-flight` — どの view からでも 1 ImportId = 1 job | `import_submit_dedups_in_flight` | Pass-measured (headless) |
| mid-flight cancel → retry | `import.cancel` が shared token を立て worker が協調 cancel、`Cancelled{resumable,stage}` terminal → `import.retry` が commit を完遂 | `import_cancel_mid_flight_then_retry_recovers` | Pass-measured (headless) |
| cross-view cancel | 別 view から `import_id`/`job_key` addressing で cancel が届く（job は view を跨ぐ） | `import_cancel_is_cross_view` | Pass-measured (headless) |
| typed recoverable | publish 失敗は `Recoverable{reason,stage,detail}` — durable manifest が stage に残り resubmit/retry が redo なしに収束 | `import_publish_failure_is_recoverable_and_resumes` | Pass-measured (headless) |
| view 非依存 | spawning view を close しても ledger entry・terminal receipt が残り他 view から観測可能 | `view_close_leaves_job_in_ledger` | Pass-measured (headless) |
| preview cooperative cancel | preview fetch job が chunk 境界で cancel token を観測し `Cancelled` terminal に落ちる | `preview_fetch_job_cancels_cooperatively` | Pass-measured (headless) |
| job/commit split 正しさ | worker は scratch controller 上で `import_verified` を dry-run、commit replay は service thread — stale-revision CAS が live revision 起点で正しく判定される | `import_stale_revision_rebase_retry_recovers`（`new_at_revision` fix の regression 検出 test — scratch が revision 0 起点だと stale-fail する事案を修正済み）、`import_commits_live_and_replays_idempotently`（`reused` flag は replay 側の `applied_replay` が mint） | Pass-measured (headless) |
| provider fault parity | provider 由来 terminal reason は `state.fault` に typed 着地（同期経路と同じ `ProviderErrorKind` tag） | `import_without_backend_or_fetch_is_typed`（`unsupported-capability` fault） | Pass-measured (headless) |
| op surface | `syn.library.jobs` が `sys.capabilities` に登録・dispatch される | `ops_registered_and_dispatch_through_runtime` | Pass-measured (headless) |

### 既知の未カバー（jobs lane・正直記録）

- ledger は app in-memory の `Arc<Mutex<LibraryJobLedger>>` —
  process 再起動越し・cross-session の job recovery は
  実行していない（durable manifest の stage 回復は
  `Recoverable`/`import.retry` が担う）。
- `mise run fmt`（`cargo fmt --all`）は引き続き
  `os error 206` で実行不能（環境制約・本 change set
  無関係）— 全 15 member package 個別の `cargo fmt -p
  <pkg> -- --check` で準拠確認済み。
- runtime `job.cancel` dispatch 経路は token 共有済みだが
  `import.cancel` action からの cancel のみ計測 — 汎用
  `job.cancel` wire からの cancel は未検証。
- 実 OS window・実 provider・v5 real-data — #114/#91/#86
  へ deferred のまま。

## ALIB-05-MW1 two-window concurrent-import CAS lane（2026-12-13 追記）

`LIB-IMPORT-07 multiple windows` 残件へ向けた characterize
slice（ALIB-05-MW1）。2 つの `AssetLibrary` view が別
`NativeShell`+`FakeDriver` window で 1 project を共有し、
2 つの distinct gated import が `commit-pending` に並ぶとき
の CAS/recovery を test-first で固定する。test-first で
書き下ろした結果 **契約は既に成立しており violated
invariant は無い** — production 変更を伴わない pure
characterization。fixture 追加は `FakeProvider::with_asset_
bytes`（provider ごとの distinct bytes）のみ。
`library_native_mount.rs` の test 関数は計 10
（`two_windows_concurrent_imports_commit_one_and_stale_
the_other` を追加 — default lane 9 件 / uitest lane
10 件・uitest-gated `uitest_adapter_pushes_refreshed_
library_spec` を含む）。

**実 OS window 2 面・実 provider/network/credential・
v5 real-data import は一切実行していない。** headless
の Pass を実 GUI 受入（#114）に昇格しない。

### 受入行 → 証拠写像（MW1 lane）

| 受入行 | 要件 | 証拠（test） | 判定 |
| --- | --- | --- | --- |
| two-window concurrent commit CAS | 2 window が共有 project で 2 distinct gated import を `commit-pending` に進めると、1 回の reconcile が一方を `committed-live`・他方を typed `stale-revision{expected,actual}` にし duplicate/corrupt commit を残さない | `two_windows_concurrent_imports_commit_one_and_stale_the_other`（w2 の `syn.library.jobs` read で `import-…07`→`committed-live{revision:rev0+1,reused:false}`・`import-…1048576`→`stale-revision{expected:rev0,actual:rev0+1}`） | Pass-measured (headless) |
| stale-revision recovery | `stale-revision` の origin window が `import.rebase`+`import.retry` で `committed-live{revision:rev0+2,reused:false}` に収束し、rebase が fault を残さない | 同上（w3 で `import.rebase` の後 `syn.library.jobs` の stale entry に fault なし → `import.retry` → `committed-live`） | Pass-measured (headless) |
| shared ledger read | 両 window が app 所有の単一 `syn.library.jobs` ledger を読み、reconcile 前後で byte-identical な wire 投影を得る（per-window copy なし） | 同上（w2/w3 の `syn.library.jobs` result が一致・per-view `ImportUiState` は各 spawning view に materialize） | Pass-measured (headless) |
| durable manifest truth | 2 import の durable manifest が `applied:true`/`stage:"committed"`、rebase 済み行の `expected_project_revision` が live revision へ書換済み | 同上（`syn.library.imports` の 2 行 assertion） | Pass-measured (headless) |

### 既知の未カバー・residual（MW1 lane・正直記録）

- **`reservation_floor` concurrent-submit race（residual
  finding）**: `synvelis-library` の `reservation_floor`
  は sibling staging dir/manifest の reserved raw を数え、
  caller-chosen `import_id` が floor 以下なら `job-state`
  で失敗する。並行 submit では先に staging dir を作った
  job が floor を吊り上げ、より小さい `import_id` の job
  が負け得る — uitest feature lane で観測（default lane
  は timing で通過）。本 slice の変更 boundary 外
  （`synvelis-library` は許可ファイル外）のため修正せず、
  test は submit 逐次化 + 後続 id を `JOB_ID_BAND`
  scale（`1<<20`）に置いて決定的にした。import_id の
  mint 経路が caller-chosen raw をどう採番するか次第で
  実害の有無が変わるため、別 slice/Issue での triage を
  推奨。
- **same-digest publish `CreateNew` race（residual
  finding）**: content-addressed blob destination は
  SHA-256 digest 由来のため、同一 bytes の並行 import は
  `PublishMode::CreateNew` で衝突し得る（敗者は
  `recoverable{publish-failed}`、retry の reuse 経路で
  収束）。dedup 意図の副作用と解釈できるが、stat→
  publish の TOCTOU で recoverable terminal が出る点は
  記録に値する。本 lane は provider ごとの distinct
  bytes でこの層を CAS 試験から分離した。
- `mise run test-app-uitest` 初回実行は GPUI test binary
  の並列 link で linker OOM（`LNK1102`）— 環境 resource
  制約で、`CARGO_BUILD_JOBS` 上限付き再実行で green。
- 実 OS window 2 面・GUI-L2・実 provider・v5 real-data —
  #114/#91/#86 deferred のまま。`LIB-IMPORT-07
  multiple windows` の headless CAS/recovery 契約は
  Pass-measured で固定済み、real-GUI 側の受入は残件。

## ALIB-05-MW2 job projection lane（2026-12-13 追記）

`LIB-IMPORT-07 multiple windows` 残件のうち View
projection 側へ向けた slice（ALIB-05-MW2）。app 所有
`LibraryJobLedger` を唯一の進行元に、`syn.library.view`
の driver-neutral `ViewSpec` へ job key/kind/view/
state/stage/progress/terminal を deterministic に投影
する。runtime job event → `library_dirty` → mount
refresh の既存経路で attach 済み全 Asset Library
window が fresh spec を受け取り、非 spawning
view/window でも同じ job を `job_key` 単位で観測して
`import.cancel` addressing を失わない。browse/
selection/pin/import surface は view-local のまま。
production 変更は `library_ui.rs`（`library_spec`
への `jobs` 引数 + `jobs_panel`）と `ui_ops.rs`
（`op_library_view` の `jobs_snapshot` 配線）のみ。
`library_native_mount.rs` の test 関数は計 13
（`two_windows_observe_same_job_and_cancel_cross_view`
と uitest-gated `uitest_adapter_pushes_job_projection_
to_all_library_mounts` を追加 — default lane 11 件 /
uitest lane 13 件）。

**実 OS window・実 GPUI mount 描画・実 provider/network/
credential・v5 real-data import は一切実行していない。**
headless の Pass を実 GUI 受入（#114）に昇格しない。

### 受入行 → 証拠写像（MW2 lane）

| 受入行 | 要件 | 証拠（test） | 判定 |
| --- | --- | --- | --- |
| ViewSpec job 投影 | `syn.library.view` の spec が ledger 全 entry を `library.jobs.table`（key/kind/view/state/stage/progress/terminal 列）に投影し、identical `(model,state,jobs)` で identical spec（deterministic） | `spec_projects_ledger_jobs_for_non_spawning_view`（view2 spec の row cell 全文一致）・`library_ui.rs` determinism unit test | Pass-measured (headless) |
| 非 spawning view の job 観測 | job を spawn していない view が同じ job を `job_key` で観測し、自身の import surface は `idle` のまま | 同上（view2 `state.import=="idle"`・row `view`=ledger view） | Pass-measured (headless) |
| job_key cancel addressing | spec の cancel `ButtonSpec`（`library.job.cancel.{job_key}`・action `import.cancel`・params `{"job_key":…}`）が非 spawning view/window から `cancel-requested` → `done`/`cancelled resumable=true` に収束。done job は affordance 無し | 同上（view2 から spec params merge で cancel）・`two_windows_observe_same_job_and_cancel_cross_view`（view B の `library_intent` で `result_ok`） | Pass-measured (headless) |
| 全 attach window への投影 | runtime job event 後に attach 済み全 `MountSpec::Library` window が fresh spec を push で受け取り、両 mount の最新 spec が identical job row を持つ | `uitest_adapter_pushes_job_projection_to_all_library_mounts`（`SynvelisTestApp`+2 `PendingMount` の `push_spec` 記録で running/terminal 両 push を bounded wait）・`two_windows_observe_same_job_and_cancel_cross_view`（2 window の refresh spec が byte-identical） | Pass-measured (headless) |
| view-local state 非混線 | job 投影は shared half — provider selection・locator containment・browse/selection/pin/import surface は view ごとに独立 | `two_windows_observe_same_job_and_cancel_cross_view`（`loc-a`/`loc-b` containment・provider selection・import surface assert）・`spec_projects_ledger_jobs_for_non_spawning_view`（view2 `idle`/view1 `cancelled`） | Pass-measured (headless) |

### 既知の未カバー・residual（MW2 lane・正直記録）

- spec の jobs panel は静的投影 — progress の視覚的
  refresh（アニメーション・virtual scroll）は driver
  側責務。投影の存在と determinism のみを固定。
- spec cell の progress/terminal は compact label で
  typed terminal 全文は `syn.library.jobs` wire が正本
  — spec を第二の ledger wire にしない設計判断
  （`docs/impl/ir/alib-05-mw2-job-projection.md`）。
- `uitest_adapter_pushes_job_projection_to_all_
  library_mounts` の event 駆動は production と同じ
  `driver.inject`+`driver.pump` 経路を使う —
  `test_app.on_event` 直叩きは FakeDriver の Ready
  bookkeeping を bypass し `post_event` が backlog に
  滞留する（初回失敗の原因として記録）。
- 実 OS window・GUI-L2・実 provider・v5 real-data —
  #114/#91/#86 deferred のまま。`LIB-IMPORT-07
  multiple windows` の View projection 契約は
  Pass-measured で固定済み、real-GUI 側の受入は残件。

## ALIB-CACHE-UX-1 catalog cache lane（2026-12-13 追記）

ALIB-03（synvelis#87）実装済みの `LibraryCache` を
Browser/Import UX の catalog browse/search 経路へ接続
する consumer wiring slice（synvelis#89
ALIB-CACHE-UX-1）。`LibraryBackend.cache` →
`LibraryViewModel` dispatch、`CatalogFetchMode::
{Normal,ForceRefresh}` による `browse.refresh`
revalidation 意味保持、canonical-root sha2 の provider
id 導出、credential resolver 交換時の principal
retire、`SYNVELIS_LIBRARY_CACHE_DIR` env の native
composition（unset/open 失敗は direct fallback）。
production 変更は `synvelis-library`（catalog.rs の
additive mode）・`synvelis-workspace`（library_ui.rs
の cache dispatch）・`synvelis-app`（library_provider
・app.rs・synvelis-native.rs）の 3 crate。新規 test
は library `tests/cache.rs` +3・`library_ui.rs` unit
+2・`tests/library_cache.rs` 新規 10・
`library_provider.rs` unit +3。

**実 OS window・実 GPUI mount 描画・実 provider/
network/credential・v5 real-data import は一切実行
していない。** headless の Pass を実 GUI 受入（#114）
に昇格しない。`run-app-native`/`sv_os_real` は
Coordinator gate で NotRun。

### 受入行 → 証拠写像（cache lane）

| 受入行 | 要件 | 証拠（test） | 判定 |
| --- | --- | --- | --- |
| cache 経由 browse/search | `LibraryBackend.cache` bind 時、cache 適格 provider の browse/search が `LibraryCache` facade 経由で fresh-hit serve（provider call 不増） | `fresh_hit_serves_index_without_provider_walk`・`catalog_cache_hit_skips_walk_and_refresh_rewalks`・`catalog_force_refresh_rewalks_within_ttl` | Pass-measured (headless) |
| `browse.refresh` revalidation | 明示 refresh が `CatalogFetchMode::ForceRefresh` で TTL 内 fresh-hit を bypass し provider walk。失敗時は aged snapshot fallback、generation bump 無し、cursor は refresh しない | `forced_refresh_rewalks_within_ttl`・`catalog_force_refresh_rewalks_within_ttl`/`_never_bumps_generation_or_loses_fallback`/`_mode_ignores_cursor_continuation` | Pass-measured (headless) |
| offline/stale の最後の索引表示 | expired index + provider Offline/Transient で `offline-cached`/`stale` coverage tag + snapshot entries を typed 投影（fault にしない） | `offline_refresh_serves_offline_cached_snapshot`・`transient_refresh_serves_stale_snapshot` | Pass-measured (headless) |
| typed fault 非 collapse | permission/auth 系は snapshot lane に collapse せず `permission-denied`/`auth-expired` typed fault。cache internal/IO は provider fault を捏造しない | `denied_refresh_is_typed_fault_and_retires_index`・`fail_catalog` の `cache-*` kind tag | Pass-measured (headless) |
| cache なし現行維持 | `cache: None`（env unset/open 失敗 fallback）で全 listing が provider direct — 既存動作を完全維持 | `uncached_backend_preserves_direct_browse`・既存全 suite（`cache: None` backend）green | Pass-measured (headless) |
| provider connection identity | `SYNVELIS_LIBRARY_DIR` canonical root から stable `ProviderId` 導出 — root ごとに cache key 分離、固定 `ProviderId::new(1)` 衝突を解消 | `provider_id_for_root` unit 3 件・`provider_switch_isolates_cache_keys` | Pass-measured (headless) |
| credential invalidation | `set_credential_resolver` 交換で `credentials_changed` → epoch bump + principal catalog/preview retire、次 Normal fetch が re-walk | `credential_replacement_retires_principal_catalog`・`catalog_credential_change_invalidates`（library 既存） | Pass-measured (headless) |
| rebind 後 cache 生存 | `project.new`/`open` の backend rebind で `Arc<LibraryCache>` が生存し fresh hit 継続 | `project_reload_rebind_keeps_cache_handle` | Pass-measured (headless) |
| ProjectAssets cache bypass | `ProviderKind::ProjectAssets` は generation ownership 未設計のため cache 対象外 — cache bound でも direct path | `catalog_cache_exempts_project_assets_provider` | Pass-measured (headless) |
| cursor continuation | `browse.more`/search cursor は index から serve され provider call を増やさず refresh もしない | `cursor_continuation_serves_from_index_without_provider_walk`・`catalog_force_refresh_mode_ignores_cursor_continuation` | Pass-measured (headless) |

### 既知の未カバー・residual（cache lane・正直記録）

- credential epoch は in-memory — app 終了中の credential
  変更は次回 resolver attach まで不可視（OS store
  version 追跡は #91 scope）。
- `SYNVELIS_LIBRARY_CACHE_DIR` の実 env 経路の native
  window 動作は未検証 — composition は
  `build-app-native` で compile/link 済み、実機確認は
  interactive lane（Coordinator gate）。
- preview byte の `LibraryCache` 経由・verified 化 —
  ALIB-03/#87 領域の deferred（NON-GOAL）。
- `ProjectAssetsProvider` の cache generation
  ownership — live project catalog revision の pin
  設計が別途必要（現状 bypass 固定）。
- 実 OS window・GUI-L2・実 provider・v5 real-data —
  #114/#91/#86 deferred のまま。

## ALIB-05 targeted import recovery lane（2026-12-13 追記）

synvelis#89 interrupted-import recovery slice。durable
`ImportManifest` だけが残った import を、memory-only pending
intent なしに explicit `import_id` で回収する経路を追加した。
production 変更は `synvelis-library` の strict recovery-read
API・manifest 消費境界 validation・commit 前 blob byte 再検証、
`synvelis-workspace` の targeted retry/rebase adoption、
`synvelis-app` の deterministic ledger key・in-flight dedup・
in-flight rebase rejection・restore resumability の strict read
化、`syn.library.imports` の per-row recovery metadata。新規
acceptance は `crates/synvelis-app/tests/sv89_manifest_recovery.rs`
の 11 test、library 側は `tests/import.rs` の strict/corruption/
reused-receipt regression。

**実 process kill、実 OS window/GUI、実 provider/network/
credential、v5 real-data import は実行していない。** restart は
headless な store/session reassembly で再現し、worker は auto
resume しない。headless の Pass を実 GUI 受入（#114）や実
provider 受入（#91）に昇格しない。

### 受入行 → 証拠写像（targeted recovery lane）

| 受入行 | 要件 | 証拠（test） | 判定 |
| --- | --- | --- | --- |
| publish 中断からの explicit retry | publish 中断後に restored `recoverable` な import が、explicit `import_id` の retry でちょうど 1 回 `committed-live` に収束し、ids/digest/byte length と asset/source/applied-import 数が正しい | `publish_interruption_targeted_retry_recovers_once_without_repin`（restored terminal・`verified` manifest row・`reused:false`・digest/byte length・project counts 1/1/1・ledger entry 1 件を assert） | Pass-measured (headless) |
| no-repin / no reopen 証明 | retry は manifest pin を権威とし、新しい pin を mint せず、完了済み verify の source stream をやり直さない | 同上（初回 import で `pin_calls=1`/`open_pinned_calls=1`、targeted retry 後も両 counter が 1 のまま） | Pass-measured (headless) |
| sidecar に無い job の回収 | last save 後に開始した import は `syn.library.imports` で `job:null` と正直に投影され、untargeted retry は malformed、explicit targeted retry だけが収束する | `manifest_without_sidecar_job_is_job_null_and_targeted_retry_converges`（`job:null`・untargeted malformed・targeted retry で project counts 1/1/1） | Pass-measured (headless) |
| stale revision の rebase+retry | sv646 stale ケースで reopen/reconcile が typed `stale-revision` を出し、live revision への targeted rebase の後の targeted retry がちょうど 1 回 commit する | `stale_reopen_targeted_rebase_then_retry_commits_once`（expected 0/actual 1・`rebase_required:true`・rebase 後 retry で revision 2・counts 1/1/1） | Pass-measured (headless) |
| restored resumable cancel | restart 後に復元された `cancelled{resumable:true}` は explicit targeted retry を受け付ける | `restored_resumable_cancelled_import_accepts_explicit_targeted_retry`（restored terminal assert の後 targeted retry が `committed-live`） | Pass-measured (headless) |
| invalid manifest taxonomy | missing/corrupt/foreign-id/unknown-format manifest は typed failure で終わり、receipt/commit/project mutation を捏造しない | `invalid_recovery_manifests_fail_typed_without_receipt_or_commit`（4 tag・project counts 0/0/0・revision 0・ledger job 無しを各 case で assert）+ library strict read taxonomy test | Pass-measured (headless) |
| provider missing no-fallback | manifest pin の provider が registry に無いときは typed `unknown-provider` で、選択中/代替 provider へ fallback しない | `missing_pin_provider_is_unknown_provider_without_fallback`（fallback provider の `pin/open_pinned` counter が両方 0、project revision/counts 不変） | Pass-measured (headless) |
| same-key in-flight dedup | 同一 deterministic `import:<tagged>` key の in-flight retry は dedup され、二重 worker を起こさない | `same_key_targeted_retry_dedups_in_flight_without_duplicate_worker`（duplicate ack `in-flight`・publisher entry 1 回・ledger entry 1 件・最終 commit 1 回） | Pass-measured (headless) |
| in-flight rebase race rejection | same ledger key が non-Done の間は `import.rebase` を受理せず、worker の古い in-memory manifest が受理済み revision を上書きしない。job 終了後の rebase+retry だけが収束する | `inflight_rebase_is_rejected_and_post_done_rebase_still_converges`（in-flight ack・manifest expected revision 不変・stale terminal・post-Done rebase で 1 commit） | Pass-measured (headless) |
| restored corrupt interrupted jobs | corrupt manifest を持つ restored non-commit/commit-pending job は sidecar claim や lenient row presence だけで `Recoverable`/resumable を主張しない | `restored_noncommit_job_with_corrupt_manifest_is_not_resumable`・`restored_commit_pending_job_with_corrupt_manifest_is_not_resumable`（両方で restored terminal `failed{interrupted}`・`manifest_valid:false`・`targeted_retry:false`）+ sv646 `pending_commit_without_manifest_is_not_resumable` / `pending_commit_unreadable_manifest_is_not_resumable` | Pass-measured (headless) |
| already-applied idempotent reuse | applied import の targeted retry は `reused:true` receipt のみで project mutation を重複させず、schema v18 row では receipt revision が記録済みの元の commit revision、legacy row では unknown/null を示す | `already_applied_targeted_retry_only_reuses_receipt`（asset/source identity 維持・counts/live revision が retry で不変・receipt revision=first commit revision）+ library `replay_same_import_is_idempotent` / `pre_v18_applied_import_migrates_to_unknown_revision_and_replay_stays_honest` | Pass-measured (headless) |
| strict recovery-read API | library が validated manifest から import id/pin/target/expected revision/reserved ids/digest evidence を再構成し、missing/corrupt/foreign-id/unknown-format を typed に分ける | `recovery_read_returns_the_validated_manifest_intent`（target 付き round-trip・reserved ids/digest/byte length assert）・`recovery_read_has_typed_missing_corrupt_foreign_and_unknown_format_failures` | Pass-measured (headless) |
| corrupt-but-parseable pin relationships | measured digest と pin digest hint/content-hash proof、byte length と expected size の矛盾は strict read と pipeline 消費の両方で拒否される。object identity は provider-opaque で digest evidence に再解釈しない | `recovery_read_rejects_pin_digest_and_size_mismatches`・`published_manifest_cannot_substitute_another_valid_blob`（valid な別 store blob Q を指す Published manifest が commit せず `Corrupt`）・unknown field fail-closed regression | Pass-measured (library) |
| pre-commit blob byte verification | Published+ resume は content-addressed path の存在だけで commit せず、参照 blob bytes を digest/byte length で再検証する。bitrot や wrong occupant は commit しない。cost は retry/commit ごとに O(blob size) | `published_blob_bitrot_is_reverified_before_commit`（Published blob bitrot → `IntegrityMismatch`・no commit）+ 既存 `existing_blob_mismatch_is_integrity_error` | Pass-measured (library) |
| live object identity equality | object identity は provider-opaque だが、pin・fetch claims/receipt の byte-for-byte equality は live path で強制する。mismatch は typed failure で commit/project mutation を作らない | `first_import_rejects_provider_object_identity_mismatch`（`IntegrityMismatch`・no applied import・no staged `source.bin`） | Pass-measured (library) |
| manifestless replay blob evidence | committed staging GC で manifest が無い replay は、成功 receipt の前に blob bytes を verify し、missing blob は staged bytes から repair して再検証し、bitrot は成功 receipt にしない。materialization evidence を default `Reused` で捏造しない | `manifestless_replay_after_gc_reuses_verified_blob_and_recorded_revision`・`manifestless_replay_after_gc_repairs_missing_blob_before_reuse_receipt`・`manifestless_replay_after_gc_rejects_bitrotted_blob` | Pass-measured (library) |
| pre-v18 applied-import migration | schema v18 は `AppliedImport.commit_revision: Option<u64>` を記録し、legacy row は `None` に migrate する。replay は live revision や manifest base revision + 1 を元の commit revision として捏造しない | `pre_v18_applied_import_migrates_to_unknown_revision_and_replay_stays_honest`（migration 後 row `None`・replay revision `None`・project mutation 無し）+ project `alib02_digest` migration assertion | Pass-measured (library/project) |

### 既知の未カバー・residual（targeted recovery lane・正直記録）

- real process kill で app worker を落とす検証は実行していない。
  本 lane の restart は durable staging/media root と project
  sidecar を残した store/session reassembly である。canonical
  library suite 既存の subprocess crash regression は通過したが、
  それを本 slice の app-level real-kill 受入に昇格しない。
- strict reader は manifest identity・format・stage/digest/
  publish evidence・pin が提供する digest/size consistency を検証
  する。object identity は provider-opaque で、sha256 形でも digest
  evidence に再解釈しない。reader 自身は blob byte を読まないが、
  `import_verified` は manifest 消費境界で同じ strict validation
  を行い、commit/reuse receipt 前に参照 blob bytes を digest/byte
  length で再検証する。この digest evidence が検出するのは
  manifest 内部の不一致と blob mismatch であり、manifest の真正性
  ではない。manifest は mutable な recovery authority なので、
  digest/size/object identity を含む全体を内部矛盾なく書き換えた
  改ざんは区別できない。byte verification は「参照 blob がその
  manifest の claim と一致する」ことだけを示す。
- byte verification は retry/commit ごとに O(blob size) の re-read
  cost を持つ。`ImportManifest` は `deny_unknown_fields` であり、
  additive layout 変更は silent drop せず `format_version` を
  上げる。`LibraryViewModel::apply` の direct caller は ledger を
  見ないため、in-flight rebase exclusion は app op boundary が
  所有する。
- ViewSpec 上の generic retry button は legacy untargeted action
  のままである。restart 後の target 推測は行わず、consumer は
  `syn.library.imports` の explicit `import_id` を `import.retry`
  /`import.rebase` に渡す。`recovery` metadata はその addressing
  を補助する additive projection であり、第二の ledger wire では
  ない。
- sidecar は save 時点の投影である。last save 後に開始した job
  は復元されず `job:null` になるが、これは欠落を隠さない意図
  された正直な投影であり、targeted retry で回収できる。
- queued/running/cancel-requested worker の auto-resume、
  `ImportIdConflict`/`SourceChanged` の「import as new id/new
  pin」製品判断、runtime 汎用 `job.cancel` wire、実 OS window/
  GUI、実 provider/network/credential、v5 real-data は引き続き
  対象外（#114/#91/#86 deferred）。

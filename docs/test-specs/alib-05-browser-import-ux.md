---
id: "TSPEC-Alib05BrowserUxH000001"
type: "test-spec"
status: "draft"
title: "ALIB-05 Browser/Import UX headless view-model + syn.library.* ops + driver-neutral ViewSpec（synvelis#89 ALIB-UX-H slice）"
created: "2026-11-15"
updated: "2026-12-13"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/89"
  changes:
    added: []
    modified: []
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements: []
  implemented-by: []
  depends-on: []
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/test-specs/asset-library.md"
    - "docs/test-specs/alib-07-fault-matrix.md"
    - "docs/test-specs/cb-09-diff-explorer.md"
    - "docs/impl/ir/cb-09-diff-explorer.md"
    - "docs/impl/exp/cb-09-diff-explorer.md"
    - "docs/impl/ir/alib-05-native-mount.md"
    - "docs/impl/ir/alib-05-import-jobs.md"
  refines: []
  refined-by: []
  derives-from:
    - "docs/designs/asset-library-design.md"
  derived-by: []
  verifies:
    - "docs/specs/asset-library.md"
    - "docs/designs/asset-library-design.md"
  verified-by:
    - "crates/synvelis-app/tests/library_browser.rs"
    - "crates/synvelis-app/tests/common/library.rs"
    - "crates/synvelis-app/tests/library_native_mount.rs"
    - "crates/synvelis-workspace/src/library_ui.rs"
  references:
    - "evidence/sv89/acceptance-ledger.md"
    - "evidence/sv89/verification.md"
  defers:
    - "https://github.com/scarecrow173/synvelis/issues/114"
    - "https://github.com/scarecrow173/synvelis/issues/91"
    - "https://github.com/scarecrow173/synvelis/issues/86"
  deferred-by: []
---

# ALIB-05 Browser/Import UX headless view-model + syn.library.* ops + driver-neutral ViewSpec

## Purpose

synvelis#89（ALIB-05 / ALIB-UX-H）の headless slice が固定する
検証意図を記録する。`synvelis-workspace::library_ui` の
per-view `LibraryViewModel`、`synvelis-app` の `syn.library.*`
op surface（`providers`/`visual`/`view`/`action`）、および
driver-neutral `ViewSpec` projection（`library_spec`）が、
`docs/specs/asset-library.md` の AL-R-16/17 と関連する
browse/coverage/pin/preview/import 契約を headless で
型付きに満たすことを保証する。

実 GPUI mount（#114）・実 provider/network/credential
backend（#91）・v5 real-data import（#86）は本 slice の
対象外であり、それらの保証が必要になった時点で別
test-spec/acceptance gate が必要。本 spec の Pass を実
GUI/実 provider/実データの受入へ昇格しない。

## Feature

ALIB-05 Browser/Import UX — Asset Library の headless
view-model・`syn.library.*` op surface・driver-neutral
ViewSpec projection

## Rules

- Rule: browse は metadata-first の opaque cursor paging で、
  `coverage` は `complete`/`partial`/`stale`/`offline-cached`/
  `never-indexed` を区別する typed tag として保持する。
  `browse.more` は保存済み cursor をそのまま provider へ渡し、
  cursor 尽きた後の呼び出しは `Malformed` fault であり
  捏造 page を返さない（AL-R-03/04、LIB-BROWSE）。
- Rule: typed state は決して collapse しない。
  `no-provider`/`unknown-provider`/
  `unsupported-capability`（search/pin/preview 非対応）、
  `offline`、`permission-denied`、`auth-expired`、`missing`、
  `cursor-invalid`、`source-changed`、`integrity-mismatch`、
  `budget-exceeded`、`cancelled`、`stale-revision`、
  `integrity-conflict`、`target-gone`、
  `publish-indeterminate`、`malformed`、`internal` は
  `LibraryReason`/`LibraryFault` または各
  surface state（`PinUiState`/`PreviewUiState`/
  `ImportUiState`/`DragUiState`）の型付き値として残り、
  empty listing・`Pass`・generic error 文字列へ丸めない
  （AL-R-04、AL-T-R-02）。
- Rule: capability は `ProviderCapabilities` を wire に
  verbatim で載せ、`supported`/`unsupported{reason}`/
  `PinCapability` tag を潰さない。capability 非対応の
  affordance は typed `Unsupported` であり empty や成功を
  装わない（AL-R-04、AC-9）。
- Rule: wire DTO（`ProviderWire`/`BrowseEntryWire`/
  `StatWire`）は `synvelis-library` の型付き値
  （`AssetObservation<u64>`/`AssetObservation<ObservedAt>`、
  `Availability`、`EntryFacts`、`ProvenanceRecord`、
  `EntryKind`）をそのまま埋め込み、`observed`/`inferred`/
  `unknown{reason}`/`stale{reason}` と availability の
  reason が end-to-end で typed を保つ。stale な byte 長を
  fresh な観測値として表示しない（AL-R-02/05）。
- Rule: すべての mutating `LibraryAction` は対象 locator を
  明示する（`provider.select`/`browse.scope`/`entry.*`/
  `preview.*`/`import.submit`/`drag.begin`）。ambient な
  selection を暗黙の target にしない — `preview.fetch`
  を含め locator は必須であり、spec が投影する button は
  常に locator を明示して emit する。
- Rule: preview は import ではない。`preview.plan` は
  `bounded`/`consent-required`/`over-budget` の plan tag を
  返し、whole-object fetch は `allow_full_object` の明示
  consent がなければ `PlanReady{consent-required}` に留まる。
  `preview.fetch` の `Ready` は unverified observation で
  あり、import job・`CommittedLive`・project revision を
  一切 mint/変更しない。`preview.cancel` は in-flight fetch
  を協調 cancel token で `Cancelled` に落とす（AL-R-05、
  AL-R-10 末項、EX-4）。
- Rule: pin は import ではない。`entry.pin` は
  `PinUiState::{Pinned{proof,object,expected_size},
  Unsupported{reason}, Failed{reason,detail}}` の証拠を
  産むだけで project を書き換えない（AL-R-06/08 の UX 面）。
- Rule: `import.submit` は `ImportIntent{import_id
  (caller-supplied idempotency key), expected_project_revision,
  source: PinnedAssetRef, target}` を構築し、submit 前に
  provider `pin` を明示的に実行する。`import_verified`/
  `rebase_import` 経由でのみ commit し、成功は
  `ImportUiState::CommittedLive`（import_id・asset_id・
  source_id・clip_id・revision・content_digest・byte_len・
  reused receipt）として現れる。revision は新規 commit と
  schema v18 row を持つ reuse では元の commit revision、
  pre-v18 legacy row の reuse では unknown/null を示す。`CommittedLive` は
  project commit の receipt であり saved `HEAD`/
  `SavedRevision` とは別軸 — save 完了を意味しない
  （AL-R-10/11、AC-4 の UX 面）。
- Rule: `StaleRevision` は `ImportUiState::StaleRevision
  {import_id, expected, actual}` として保持され、明示的な
  `import.rebase` + `import.retry` でのみ回復する。
  `IntegrityConflict`（同一 import id・異 digest replay）・
  `Failed{reason}`・`Cancelled` も typed のまま。
  stage-level manifest recovery（`inspect_imports`）は本
  slice では別 op として surface しない（AL-R-11）。
  2026-12-13 の targeted recovery lane が explicit target
  による retry/rebase 経路を追加した（後述）。
- Rule: drag は ghost のみ。`drag.begin` は
  `DragUiState::Ghost{locator, display_name}` を立てるが
  Project Asset/Source/Clip record を verified import+commit
  前に作らず、project revision を動かさない。`drag.drop`
  で `Idle` に戻る（AL-R-16 pending drag/drop ghost 条項）。
- Rule: `syn.library.action` の action-level failure は op
  error にせず `state.fault`/typed surface state に着地
  させる。malformed params・未知 action tag・未登録
  view_id・wrong-kind view・unbound backend は typed
  `ErrorBody`（`invalid_params`/`unavailable`）であり、
  backend 未 bind 時に provider catalog を捏造しない
  （`syn.library.providers` は空 list、view/action op は
  `unavailable`）。
- Rule: `library_spec(&LibraryViewModel)` は同一
  `(model, state)` に対し deterministic で、component key
  は `library.*` 名前空間で一意。executable な affordance
  のみが `Button` になり、typed state は `Label`/`Table`
  cell として観測可能に投影される。
- Rule: provider 切替（`provider.select`）は provider-bound
  state を全て invalidate する — entries・cursor・coverage・
  search・selection・stat・pin・preview・scope・drag ghost
  は前 provider のものを残さず、切替後の browse は新
  provider の root からやり直す。未知 provider は
  `unknown-provider` fault で現 provider を保持する。
  pending import intent も provider-bound な pin 証拠を
  持つため切替で破棄され、legacy の target なし
  `import.retry` は typed fault になる。targeted
  recovery lane 以降、explicit `import_id` を持つ retry/
  rebase は manifest pin の provider を resolve するため
  provider 切替後でも回収できる — ただし
  `CommittedLive` receipt は project commit の事実で
  あり provider を跨いで残る。
- Rule: `LibraryViewState` は view-local（provider 選択・
  scope・entries・cursor・search・selection・stat・
  pin/preview/import/drag surface・fault）のみを保持し、
  provider/project の authority を持たない。view 削除で
  model ごと破棄され、非 library view には model を
  materialize しない（lazy materialization）。

## Examples

- Example: `browse_pages_and_typed_states` /
  `browse_pages_and_cursor_invalid` — `Partial` coverage の
  page → `browse.more` で `Complete` に遷移し cursor が
  尽きた後の `browse.more` は `Malformed` fault。
- Example: `unsupported_search_is_typed_not_empty` /
  `unsupported_capabilities_stay_typed` — search/pin/preview
  非対応 provider で `unsupported-capability`・
  `PinUiState::Unsupported`・`PreviewUiState::Failed` が
  型付きで残り、entries は empty のまま「0 件成功」に
  見せない。
- Example: `browse_complete_empty_is_not_failure` — 真の
  0 件は `coverage:"complete"` + entries 空であり fault
  ではない（`Empty` と `Unsupported` の区別）。
- Example: `stat_preserves_availability_distinctions` /
  `entry_wire_preserves_observation_and_availability_tags` —
  `Offline`/`Missing{detail}`/`Unavailable{reason}` と
  `Stale{reason}`/`Unknown{reason}` observation が wire
  でも tag を保つ（stale byte_len が fresh に見えない）。
- Example: `preview_plan_consent_and_fetch_ready` /
  `search_stat_pin_and_preview_flow` — size 不明 entry の
  preview は `consent-required` で gate され、consent 付き
  fetch の `Ready` 後も `import.state=="idle"`・project
  revision 不変。
- Example: `preview_cancel_is_typed` — cancel は
  `PreviewUiState::Cancelled`。
- Example: `preview_cancel_does_not_poison_later_plan` —
  cancel 済み token が後続 `preview.plan` の stat probe を
  汚染せず、plan は正しい size hint で classify される
  （regression: cancel token は fetch 専用）。
- Example: `pin_unsupported_and_supported` — pin 非対応は
  `PinUiState::Unsupported`、対応時は `Pinned{proof:
  "immutable-object"}` であり project revision は不変。
- Example: `drag_ghost_never_mutates` /
  `drag_ghost_never_mutates_project` — ghost 中も import
  surface は `idle`、project revision 不変。
- Example: `malformed_and_implicit_actions_are_typed` /
  `malformed_action_params_are_invalid_params` — provider
  未選択の browse は `no-provider`、未知 provider は
  `unknown-provider`、ports 無し import.submit は
  `malformed`、未知 action tag は op error `invalid_params`。
- Example: `import_committed_live_with_receipt` /
  `import_commits_live_and_replays_idempotently` —
  `import.submit` が `CommittedLive` receipt（import_id・
  asset_id・source_id・digest・byte_len・reused=false）を
  返し live revision を進め、同一 import_id replay は
  `reused=true` の冪等終端。
- Example: `import_without_backend_or_fetch_is_typed` —
  import services 未 bind は `malformed` fault、
  `open_pinned` 非対応 provider は typed fault で
  `committed-live` を捏造しない。
- Example: `ops_registered_and_dispatch_through_runtime` /
  `open_view_projects_providers_state_and_spec` /
  `view_rejects_unregistered_and_wrong_kind` /
  `close_removes_view_and_model` /
  `unbound_backend_is_typed_not_fabricated` /
  `provider_switch_invalidates_bound_state` /
  `provider_switch_scopes_import_surface` /
  `library_backend_survives_project_new` — op 登録・
  `sys.capabilities` 露出・view lifecycle・deterministic
  ViewSpec・wrong-kind/unbound の typed reject・provider
  切替時の bound state 無効化（pending intent 破棄・
  `CommittedLive` 温存）・`project.new` 後の backend
  rebind。
- Example: `import_stale_revision_rebase_retry_recovers` —
  先行 commit で live revision が進んだ後、旧 revision を
  pin した `import.submit` は `StaleRevision{expected,
  actual}` を返し engine に commit を通知しない。別
  import_id の `import.rebase` は `malformed` fault、
  pending intent への rebase + `import.retry` で commit
  され revision が 1 度だけ進む。
- Example（unit、`library_ui.rs` `#[cfg(test)]`）:
  `providers_and_select_roundtrip`（spec determinism）、
  `browse_complete_empty_is_not_failure`、
  `browse_pages_and_cursor_invalid`、
  `unsupported_search_is_typed_not_empty`、
  `search_mode_survives_refresh_and_more`、
  `pin_unsupported_and_supported`、
  `stat_preserves_availability_distinctions`、
  `entry_wire_preserves_observation_and_availability_tags`、
  `preview_plan_consent_and_fetch_ready`、
  `preview_cancel_is_typed`、
  `preview_cancel_does_not_poison_later_plan`、
  `drag_ghost_never_mutates`、
  `malformed_and_implicit_actions_are_typed`、
  `import_committed_live_with_receipt`（typed failure まで
  — fake の `open_pinned` 非対応を確認）。

## Guarantees

- `syn.library.*` 4 op が `AppService`/`UiRuntime` dispatch
  経路で登録・応答し、`syn.library.view` が providers・
  typed `LibraryViewState`・deterministic `ViewSpec` を
  そのまま返す。
- browse/search/stat/pin/preview/import/drag の全 surface
  state が typed で、unsupported/offline/missing/stale/
  cancelled が empty・成功・generic error に collapse
  しない。
- preview `Ready` ≠ verified import、pin `Pinned` ≠
  project write、`CommittedLive` ≠ saved HEAD — 3 つの
  状態分離が test で固定される。
- import は `import_verified`/`rebase_import` +
  `ProjectController` のみを通り、同一 `ImportId` replay が
  `reused` 冪等になる。失敗は `StaleRevision`→rebase→retry
  または typed `Failed`/`Cancelled`。
- unbound backend は空 catalog + typed `unavailable` で
  あり、provider/catalog を捏造しない。
- `library_spec` が deterministic・stable `library.*` key・
  同一 state で同一 serialization を満たす。

## Non-goals

- 実 GPUI/GPUI-component mount・実 window/OS/IME —
  synvelis#114 が Owner。`ViewSpec` の driver 側
  rendering 実装は別 slice。
- 実 provider・実 network・実 credential store —
  synvelis#91（ALIB-07 fault matrix）と #88/#90/#331 が
  Owner。本 slice の provider は scripted in-memory
  `FakeProvider` のみ。
- v5 real-data import・`inspect_imports` の stage-level
  manifest recovery op・`syn.library.jobs` cross-view
  recovery ledger — deferred。
- `CallOutcome::Job` wrapping による長時間 preview
  fetch/import の mid-flight cancel — 本 slice は service
  thread 同期実行（`syn.vcs.*` と同じ）。協調 cancel
  token は preview read loop に配線済みで、job-thread 化は
  contract 変更なしに後続可能。
- `LibraryCache`-backed preview（ALIB-03/#87 領域）。
- provider capability の実値（Git/LFS/WebDAV 固有の pin
  proof・ETag semantics）は provider 側 gate の責務 —
  本 slice は wire が typed 値を潰さないことのみ保証。

## Risk

- `library_ui.rs` は約 3000 行の単一モジュール —
  view-model・action・wire DTO・ViewSpec projection・
  `LibraryViews` registry が同居する。責務は型で分離済み
  だが、実 provider 配線（#91）や `syn.library.jobs`
  ledger 追加時に拡張点の整理が必要になる可能性。
- `import.submit` の `Io`/`Corrupt`/`PublishFailed`/
  `JobState` `ImportError` は `ImportUiState::Failed
  {reason:"internal"}` に丸められる（`IntegrityMismatch`/
  `CommitRejected`/`PublishIndeterminate`/`Provider` は
  typed）— stage-level の回復可能性（`Recoverable`
  resume token 等）の typed 表現は `syn.library.jobs`
  ledger slice で拡張が必要。
- synchronous op 実行は長時間 fetch で service thread を
  占有する — headless slice の既知制約であり、job 化は
  `CallOutcome::Job` 導入時に対処。

## ALIB-05 native mount lane（2026-11-24 追記 / synvelis#89 ALIB-UX-OS enabler）

`synvelis-native`（GPUI 実 shell binary）の製品 composition が
`SYNVELIS_LIBRARY_DIR` で実 `LocalFolderProvider` backend を、
`SYNVELIS_PROJECT_DIR` で実 `ImportStore`/`LocalBlobDir`/
`StagedBlobPublisher` import ports を bind し、
`SYNVELIS_ASSET_LIBRARY` gate が `syn.library.visual
{action:"open"}` → `syn.library.view` の返却 ViewSpec を
verbatim で `ViewHost` に mount する経路を headless に固定する
slice。headless lane（上記 Rules/Examples）が op 契約と spec
形を固定済みであり、本 lane は「同じ wire 契約を native
mount 経路がそのまま載せられる」ことを検証する。

### Rules（mount lane）

- Rule: mount は `syn.library.view` の返却 spec を verbatim で
  `ViewHost`/`MountSpec::Library` に載せ、アプリ層で第二の
  spec 形へ再解釈しない（`mount_variant_diff_view` と同型の
  mount 契約）。
- Rule: library model は sealed app の `LibraryViews` 内に
  あり、shared screen-state cell を持たない。
  `syn.library.*` dispatch / `synvelis.library` target の
  action で shell の library-dirty mark を立て、run loop
  （native）と uitest adapter（同一 semantics）が
  `syn.library.view` を再読みし、返却 spec が変わったとき
  だけ `ViewHost::update_view` を push する。
- Rule: `SYNVELIS_LIBRARY_DIR` 未設定・設定値が不正な
  folder を指すとき、backend は unbound のまま（session を
  殺さない）で、`syn.library.*` op は typed `unavailable`
  fault を返し spec 再読みは `None`（捏造しない）。
- Rule: Asset Library view は registry-adopted dock-domain
  view — window destroy で pool され、mount/close/
  browse/pin/preview は project revision・engine・
  transport・project name を汚さない（headless lane 行の
  製品経路版）。
- Rule: spec 内の Button/TableSelection は
  `synvelis.library` target を持ち、shell は action を
  `syn.library.action` へ route する。entries table の
  `select{row}` は live spec の `library.entries` locator
  列から `entry.select{locator}` へ解決する
  （`LibraryAction` は `#[serde(tag="action",
  deny_unknown_fields)]`）。

### Examples（mount lane、headless）

- `library_view_mounts_wire_spec_verbatim` — visual open→
  view→mount で `ViewHost::spec()` が wire spec と一致。
- `mounted_view_projects_real_local_folder_state` — temp-dir
  fixture root を指す実 `LocalFolderProvider`（fake ではなく
  製品と同じ provider 種別）で browse/stat/pin/preview の
  typed 状態を投影（pin proof は `conditional-strong`）。
- `import_submits_through_real_import_ports` — 実
  `ImportStore`/`LocalBlobDir`/`StagedBlobPublisher` 経由で
  `import.submit` が `committed-live` receipt を返し blob が
  project media root に commit される。
- `mount_lifecycle_and_browse_ops_leave_project_authority_
  untouched` — mount/attach/browse/pin/preview/detach/close
  で revision/engine/transport/project name が不変。
- `unbound_backend_ops_answer_typed_unavailable` — backend
  未 bind で `providers` は空 list・view/action op は
  `unavailable`、shell の spec 再読みも `None`。
- `native_shell_attaches_marks_dirty_and_re_reads_library_
  spec` — `NativeShell`+`FakeDriver` で attach→
  dock_domain 採用→dirty mark→spec 再読み→destroy pool→
  close。
- `uitest_adapter_pushes_refreshed_library_spec`（`uitest`
  feature gate）— uitest adapter が dirty mark→spec 再読み→
  `update_view` push を run loop と同じ意味論で行う。
- `library_command_intent_decodes_and_routes_to_library_
  action` — mounted control 発行の `rvf.ui.command.v1`
  action intent（`synvelis.library` target + params）が
  decode admission を通り、Button params verbatim /
  entries table `select{row}`→`entry.select{locator}` で
  `syn.library.action` に到達して typed state を動かす。
- `library_command_intent_rejects_params_on_non_admitted_
  target` — 非 admission target の params 付き action は
  decode で `invalid_params` reject（admission の狭さ
  pin）。

### Non-goals（mount lane・deferred 継続）

- 実 OS window/GPU/IME/focus/keyboard — synvelis#114（実 OS
  受入 lane）に deferred のまま。
- ~~`binding.rs::decode_view_command` の params
  admission~~ — **2026-11-24 解消**: Coordinator 承認の
  lease 拡張で `synvelis.library` を admission に追加
  （`LIBRARY_TARGET` const を binding.rs に集約・doc
  comment 更新）。mounted spec control の
  `rvf.ui.command.v1` action intent は decode を通り
  `syn.library.action` へ到達する（Examples の wire
  command 2 test で固定）。
- `syn.library.jobs`・`import.cancel` action・
  `CallOutcome::Job` 化 — 上記 Non-goals の通り別 slice。
- Git/network/credential provider の mount — #90/#91 領域。

## ALIB-05 import jobs lane（2026-11-25 追記 / synvelis#89 ALIB-UX-H 続 slice）

`preview.fetch`/`import.submit`/`import.retry` を service thread の
同期 op から `CallOutcome::Job` 化し、app 所有の `syn.library.jobs`
ledger が cross-view の進行・cancel・typed terminal を投影する
slice。job は project を書かない — commit は service thread 上の
reconcile に委ねる job/commit split を headless に固定する。

### Rules（jobs lane）

- Rule: job action は即座に job ack を返し、worker を service
  thread から切り離す。`Service::call` 経路では
  `CallOutcome::Job`（ruviform が worker thread・`job` 系
  event・`job.cancel` ルーティングを所有）を返し、直接
  `op_library_action` 経路では app が spawn した thread で同じ
  `run_plan_job` 本体を走らせ `{job_key, queued:true}` を ack する。
  どちらの経路でも terminal は同一の app 所有 ledger に着地する。
- Rule: `syn.library.jobs` ledger が cross-view の唯一の進行元。
  key は `import:<tagged-import-id>` / `preview:<view-instance>` —
  同一 key の live job がある resubmit は `in-flight` を答え
  double-register しない（一つの `ImportId` はどの view からでも
  一つの job）。entry は `state`（`queued`/`running`/
  `cancel-requested`/`done`）・`stage`・`progress{done,total,
  detail}`・`cancel_requested`・`pending_commit`・`epoch`・
  `terminal` を verbatim で wire に投影する。
- Rule: worker は project を書かない — job/commit split。import
  job は dry-run scratch `ProjectController`（`new_at_revision`
  で live revision 起点・`JOB_ID_BAND` の id band を live
  generator から切り出し）上で `import_verified` を走らせ、
  manifest が published に達した時点で `pending_commit` に
  park する。`op_library_view`/`op_library_action`/
  `syn.library.jobs` の各 read 経路が先ず `reconcile_jobs` を
  実行し、parked commit を本物の controller で replay してから
  投影を返す — ledger が project の見ていない commit を報告
  しない。
- Rule: job terminal は typed のまま潰れない — `committed-live`
  （receipt 全部・`reused` flag 付き）/`already-applied`/
  `cancelled{resumable,stage}`/`failed{reason,detail}`/
  `recoverable{reason,stage,detail}`（runtime failure では worker
  が到達した durable stage、restart recovery では strict に valid
  な durable manifest がある場合だけ `import.retry`/resubmit が
  完遂できる）/`stale-revision
  {expected,actual}`/`preview-ready`/`preview-plan`。
  provider 由来の terminal reason は `provider_kind_from_tag` で
  `state.fault` にも typed 着地し、同期経路の fault と区別が
  つかない。
- Rule: `import.cancel` は cooperative かつ cross-view —
  `import_id`（`import:<id>` key に解決）または `job_key` で
  addressing し、共有 cancel token を立てる。worker と publish
  stage が境界ごとに token を見て協調的に落ちる。応答は
  `cancel-requested`/`terminal`/`unknown-job`。
- Rule: view close は job を殺さない — ledger entry の `view` は
  terminal の materialize 先に過ぎず、spawning view が閉じても
  receipt は ledger に残り、他 view からの `syn.library.jobs`
  read で観測できる。key 再利用時は `epoch` が進み stale
  observation と新 run を混同しない。
- Rule: runtime 経路では `job` event が shell の library-dirty
  mark を立て、run loop / uitest adapter（同一 handle・同一
  semantics）が `syn.library.view` を再読みして spec が変わった
  ときのみ push する — mount lane の refresh 契約が job 由来の
  変更にもそのまま効く。

### Examples（jobs lane、headless）

- `job_ack_and_ledger_wire_shape` — `import.submit` の ack が
  `{job_key, queued:true}`、`syn.library.jobs` が
  `{job_key,kind,view,import_id,state,stage,cancel_requested,
  pending_commit,epoch,terminal}` の wire entry を返す。
- `import_submit_dedups_in_flight` — gate で止めた in-flight
  job への再 submit が `in-flight` を返し ledger の entry 数が
  増えない。
- `import_cancel_mid_flight_then_retry_recovers` — publish 手前で
  park した job へ `import.cancel` → typed `cancelled` →
  `import.retry` が commit を完遂。
- `import_publish_failure_is_recoverable_and_resumes` — fail-once
  publisher で `Recoverable{stage}` terminal に落ち、再 submit
  で done `committed-live` まで収束（stage をやり直さない）。
- `import_cancel_is_cross_view` — 別 view から `job_key`/
  `import_id` addressing で cancel が届く。
- `view_close_leaves_job_in_ledger` — spawning view を閉じても
  ledger entry が残り terminal が投影される。
- `preview_fetch_job_cancels_cooperatively` — gated reader の
  mid-read で cancel token を観測し `cancelled` terminal へ。
- `job_actions_run_through_runtime_job_lane` — `Service::call`
  経路の `CallOutcome::Job` ack `{job,label}`・`rt.poll` の
  `Event::Job{Finished}`・その後の `syn.library.jobs` reconcile
  が `committed-live` に着地する runtime lane。
- `import_submits_through_real_import_ports`（native mount lane）
  — 実 import ports 経由でも job 化経路で `committed-live`
  receipt に到達する。

### Non-goals（jobs lane・deferred 継続）

- job ledger の永続化・process 再起動越しの recovery — jobs lane
  時点では app in-memory の `Arc<Mutex<LibraryJobLedger>>`。
  targeted recovery lane（後述）が durable manifest からの
  explicit user-driven retry/rebase を追加する。queued/running
  worker の auto-resume は引き続き対象外。
- runtime `job.cancel` op wire（`job.cancel` dispatch 経路その
  もの）— `import.cancel` action と token 共有済みだが、汎用
  `job.cancel` → library cancel への言及は runtime 契約側の
  責務。
- preview byte の `LibraryCache` 経由・verified 化 — ALIB-03/
  #87 領域。job の `PreviewReady` は引き続き unverified
  observation。

## ALIB-05-MW1 two-window concurrent-import CAS lane（2026-12-13 追記 / synvelis#89 LIB-IMPORT-07 multiple windows）

`LIB-IMPORT-07 multiple windows` 残件へ向けた characterize
slice。2 つの `AssetLibrary` view が別 `NativeShell`+
`FakeDriver` window で 1 project を共有し、2 つの distinct
gated import が `commit-pending` に並ぶとき、reconcile が
一方を `committed-live`・他方を typed `stale-revision` に
し、origin window の `import.rebase`+`import.retry` が完遂
して両 window が同一 `syn.library.jobs` を読む契約を
headless に固定する。test-first で書き下ろした結果
**契約は既に成立しており violated invariant は無い**
— production 変更を伴わない pure characterization
（`FakeProvider::with_asset_bytes` fixture 追加のみ）。

### Rules（MW1 lane）

- Rule: `commit-pending` に park した複数 import の
  reconcile は ledger key（`import:<tagged-id>`）順の
  1 回の atomic pass で replay され、先に commit した
  import は `committed-live`（live revision 起点 +1）、
  同じ `expected_project_revision` を pin した後続は
  live revision が動いたため typed
  `stale-revision{expected,actual}` になる — duplicate
  または corrupt commit を残さない（CAS 不変条件）。
- Rule: `stale-revision` を受けた origin window は
  `import.rebase`（manifest の `expected_project_revision`
  を live revision へ書換・同期 op）+ `import.retry`
  （同一 ledger key で job lane へ再投入）で
  `committed-live` に収束する。rebase は fault を残さず、
  retry の commit は連続する live revision に着地する。
- Rule: 両 window は app 所有の単一 `syn.library.jobs`
  ledger を読む — per-window の job copy は存在せず、
  reconcile 前後で両 window の wire 投影は一致する。
- Rule: content-addressed blob destination は SHA-256
  digest 由来のため、同一 bytes の並行 import は publish で
  `CreateNew` race になる。synvelis#1001 の修正で敗者の
  `DestinationExists`+`NotPublished` は publish 失敗では
  なく並行 publish の信号として扱われ、勝者の bytes を
  検証して `Reused` へ収束する — 別 example
  （`two_windows_same_digest_imports_converge_to_reuse`）
  がこの収束を固定する。本 CAS lane は provider ごとに
  異なる bytes を供給して publish 層を分離する。
- Rule: `reservation_floor` は generator draw の
  asset/source/clip raw のみを数え、caller-chosen
  `import_id` は冪等キーとして floor 対象外
  （synvelis#1001）。本 lane は先行 job の durable
  manifest を待ってから小さい `import_id` を submit する
  — sibling staging state が存在する決定的な interleave で、
  修正前は `job-state` で失敗した経路を固定する。

### Examples（MW1 lane、headless）

- `two_windows_concurrent_imports_commit_one_and_stale_the_
  other`（`library_native_mount.rs`、default/uitest 両
  feature lane）— 2 view・2 window・2 provider（distinct
  bytes）・2 import が `commit-pending` に並ぶ。先に
  submit した `import-…08`（小 band seed）の durable
  manifest を待ってから `import-…07` を submit し、
  sibling staging state が存在する決定的 interleave を
  作る（synvelis#1001 race 1 — 修正前は `job-state`
  floor collision で失敗）。w2 の `syn.library.jobs` read
  が 1 回の reconcile で `import-…07`→`committed-live
  {revision:rev0+1,reused:false}`・`import-…08`→
  `stale-revision{expected:rev0,actual:rev0+1}` を投影。
  view_a の `import.rebase`+`import.retry` が
  `committed-live{revision:rev0+2,reused:false}` に収束し、
  最終 ledger は両 window で一致・`asset_id`/`source_id`
  は distinct・`syn.library.imports` の durable manifest
  2 行は `applied:true`/`stage:"committed"`、rebase 済み
  行の `expected_project_revision` は `rev0+1` を保持する。
- `two_windows_same_digest_imports_converge_to_reuse`
  （同 file）— 2 provider が byte-identical asset を供給し
  1 つの content-addressed blob destination を共有する。
  `GatePublisher` が両 publish を `stat→NotFound` 観測後に
  park させるため `CreateNew` race が決定的に発火し、勝者
  `created`・敗者 `reused` の manifest 記録で収束する
  （synvelis#1001 race 2 — 修正前は敗者が
  `recoverable{publish-failed}`）。以降の CAS・rebase・
  retry 契約は distinct-bytes lane と同一で、2 manifest の
  `content_digest` が一致することも assert する。

### Guarantees / Non-goals（MW1 lane）

- 上記契約が headless（`NativeShell`+`FakeDriver`・
  scripted provider・temp-dir import ports）で
  Pass-measured であることのみを保証する。実 OS window
  2 面・実 provider・実 credential・v5 real-data は
  synvelis#114/#91/#86 に deferred のまま。
- かつて観測・記録のみだった `reservation_floor` の
  concurrent-submit race と same-digest publish
  `CreateNew` race は synvelis#1001 で `synvelis-library`
  側を修正済み — 上記 2 example が fail→pass を固定する
  （library 層の deterministic regression は
  `crates/synvelis-library/tests/import.rs` の
  synvelis#1001 section）。real-GUI 側の受入は
  #114/#91/#86 deferred のまま。

## ALIB-05-MW2 job projection lane（2026-12-13 追記 / synvelis#89 job key/kind/state/stage/progress/terminal の ViewSpec 投影）

`LIB-IMPORT-07 multiple windows` 残件のうち View projection
側へ向けた slice。app 所有の `LibraryJobLedger` を唯一の
進行元とし、`syn.library.view` が返す driver-neutral
`ViewSpec` へ job key/kind/view/state/stage/progress/
terminal を deterministic に投影する。runtime job
progress event 後に attach 済み全 Asset Library window が
fresh spec を受け取り、job を spawn していない view でも
同じ job を `job_key` 単位で観測して `import.cancel`
addressing を失わない。browse/selection/pin 等の
view-local state は混線させない。

### Rules（MW2 lane）

- Rule: `library_spec(model, jobs)` は `jobs` に
  `LibraryViews::jobs_snapshot()`（`reconcile_jobs` 後の
  app 所有 ledger 投影）を取り、`library.jobs` panel に
  `library.jobs.table`（columns: `key`/`kind`/`view`/
  `state`/`stage`/`progress`/`terminal`）を 1 行 1 job で
  描く。cell 語彙は serde wire tag と同一 source
  （kebab-case）で、`syn.library.jobs` wire 投影と drift
  しない。identical `(model, state, jobs)` は identical
  spec を返す（deterministic）。
- Rule: `state != done` の各 job に
  `library.job.cancel.{job_key}` の cancel `ButtonSpec`
  を 1 つ置く。action は `import.cancel`、params は
  `{"job_key": <job_key>}` — ledger entry を key で
  address する `syn.library.jobs` と同じ addressing で、
  spawn していない window/view からも cancel が届く。
  `done` job は cancel affordance を描かない。
- Rule: job panel は spec の shared half であり、
  browse/selection/pin/import surface は従来どおり
  view-local のまま — 非 spawning view の spec は同じ
  job row を持つが、自身の `state.import` は `idle` を
  保ち、cancel は ledger entry にだけ効く。
- Rule: runtime job progress/terminal event は既存の
  `Event::Job` → `library_dirty` → mount refresh 経路を
  そのまま使い、attach 済み全 `MountSpec::Library`
  window が fresh spec（jobs panel 入り）を push で受け取る
  — driver-neutral で、Browser projection と 2-window/
  headless mount の両 lane が同一 `ViewSpec` を観測する。

### Examples（MW2 lane、headless）

- `spec_projects_ledger_jobs_for_non_spawning_view`
  （`library_browser.rs`、default/uitest 両 feature
  lane）— view1 が gated import を submit し
  `materializing` で park。spawn していない view2 の
  `syn.library.view` spec が同一 job row
  （`kind=import-submit`・`state=running`・
  `stage=materializing`・`progress="3/5 materializing"`・
  `terminal="—"`・`view`=ledger view）と
  `{"job_key":…}` params の cancel button を持ち、
  view2 の `state.import` は `idle` のまま。view2 から
  spec params merge の `import.cancel` が
  `cancel-requested` → `done`/`cancelled
  resumable=true` に収束し、両 view の spec が terminal
  row を投影（done は cancel button 無し）・view2 の
  import surface は `idle`・view1 は `cancelled`。
- `two_windows_observe_same_job_and_cancel_cross_view`
  （`library_native_mount.rs`、default/uitest 両
  feature lane）— 2 view・2 `NativeShell`+`FakeDriver`
  window・provider/locator を分離（`loc-a`/`loc-b`・
  `PROVIDER_TAG`/`PROVIDER_TAG_B`）。view A が gated
  import を submit すると、両 window の refresh 済み
  spec が byte-identical な job row と等しい cancel
  params を持つ。view B 側の `library_intent` で
  `import.cancel` が `result_ok` し、terminal spec push
  が両 mount で `done`/`cancelled resumable=true`・
  cancel button 消滅を示す。view-local 隔離（provider
  selection・locator containment・各 view の import
  surface）も併せて assert。
- `uitest_adapter_pushes_job_projection_to_all_library_
  mounts`（`library_native_mount.rs`、
  `#[cfg(feature="uitest")]`）— `SynvelisTestApp` に
  2 つの `PendingMount`（`MountSpec::Library`）を立て、
  `push_spec` closure が受けた spec を記録。win_a の
  view で import submit → Tick drain で両 mount の
  最新 push spec が running job row を持つまで bounded
  wait。win_b の push spec params で cancel → 両 mount
  の terminal push（`done`/`cancelled resumable=true`）
  を bounded wait。実 adapter の push 経路（driver
  `update_view`）越しに job projection が全 mount へ
  deterministic に届くことを固定する。

### Guarantees / Non-goals（MW2 lane）

- 上記契約が headless（`NativeShell`+`FakeDriver`・
  `SynvelisTestApp`+`FakeDriver`・scripted provider・
  temp-dir import ports）で Pass-measured であることのみ
  を保証する。実 OS window・実 GPUI mount の描画・
  実 provider/network/credential・v5 real-data は
  synvelis#114/#91/#86 に deferred のまま。
- jobs panel は表示投影であり ledger の第二の正本では
  ない — cancel は spec の params が運ぶ `job_key`
  addressing で `import.cancel` action に届き、
  `syn.library.jobs` op・reconcile・terminal wire は
  従来どおり ledger が正本。`job.cancel` 汎用 wire・
  ledger 永続化は synvelis#643 系の別 slice。
- `run-app-native`/`sv_os_real` interactive lane は
  本 slice では実行しない（Coordinator gate）。

## ALIB-CACHE-UX-1 catalog cache lane（2026-12-13 追記 / synvelis#89 ALIB-03 consumer wiring）

ALIB-03（synvelis#87）で実装済みの `LibraryCache` を
Browser/Import UX の catalog browse/search 経路へ接続する
slice。cache はこれまで tests でしか使われず、workspace は
browse/search を provider へ直接呼んでいたため、親仕様
`docs/specs/asset-library.md` の「paging/往復で再スキャン
しない」「offline/stale の最後の索引表示」を製品経路で
満たせていなかった。本 lane は `LibraryBackend.cache` →
`LibraryViewModel` → `catalog_browse`/`catalog_search`
dispatch、`CatalogFetchMode::{Normal,ForceRefresh}` による
`browse.refresh` の revalidation 意味保持、provider
identity の canonical-root 導出、credential resolver 交換時
の principal retire を headless に固定する。

### Rules（cache lane）

- Rule: `LibraryBackend.cache: Option<Arc<LibraryCache>>`
  が bind されているとき、cache 適格 provider
  （`ProviderKind::ProjectAssets` 以外）の browse/search は
  `LibraryCache::browse_with_mode`/`search_with_mode` 経由で
  catalog index を引く。`CacheError::Provider` は既存
  `fail_provider` へ verbatim 写像し、cache internal/IO
  failure は `LibraryReason::Internal` + `cache-*` kind
  tag の typed fault であって provider fault を捏造しない。
- Rule: `cache: None`（`SYNVELIS_LIBRARY_CACHE_DIR` 未設定、
  または `LibraryCache::open` 失敗の typed diagnostic 付き
  fallback）は従来の direct provider 呼出を完全に維持する
  — `browse.refresh` を含む全 listing が provider へ届き、
  cache open 失敗で browse 全体を不可用にしない。
- Rule: `browse.refresh` は明示的 revalidation gesture で
  あり `CatalogFetchMode::ForceRefresh` — TTL 内でも
  fresh-hit を bypass して provider walk し、失敗時は既存
  aged snapshot fallback（`offline-cached`/`stale`）を使う。
  `CatalogGeneration` bump で refresh してはならない
  （generation は caller-pinned key で、bump は offline
  fallback の aged snapshot を失わせる）。cursor
  continuation（`browse.more`・search cursor）は refresh
  しない — cursor page は index から serve され provider
  call を増やさない。
- Rule: `ProviderKind::ProjectAssets` は cache 対象外 —
  catalog revision が live project session の所有で
  generation ownership が未設計のため direct path を維持
  する（cache bypass の明示固定）。
- Rule: provider connection identity は
  `SYNVELIS_LIBRARY_DIR` の canonical root から sha2 で
  derive した stable `ProviderId`（`provider_id_for_root`）
  — root ごとに cache key が分かれ、固定
  `ProviderId::new(1)` の key 衝突を解消する。
- Rule: `SynvelisApp::set_credential_resolver` による
  credential resolver 交換は `LibraryCache::
  credentials_changed(principal)` を呼び、credential
  epoch bump + 当該 principal の catalog/preview entry を
  retire する（保守的 invalidation — resolver の値等価
  比較は行わない。epoch は in-memory で、closed-app の
  credential 変更は #91 の実 credential lane まで不可視）。

### Examples（cache lane、headless）

- `catalog_force_refresh_rewalks_within_ttl` /
  `catalog_force_refresh_never_bumps_generation_or_loses_
  fallback` /
  `catalog_force_refresh_mode_ignores_cursor_continuation`
  （`synvelis-library/tests/cache.rs`）— forced
  revalidation が TTL 内 walk・generation 不変・aged
  fallback 保持・cursor 非 refresh を固定。
- `catalog_cache_hit_skips_walk_and_refresh_rewalks` /
  `catalog_cache_exempts_project_assets_provider`
  （`library_ui.rs` unit、`library_ui::tests`）— Normal-mode
  list が fresh index を serve して provider `browse`
  call を増やさず、`browse.refresh` が TTL 内で re-walk、
  `ProjectAssets` kind が cache bound でも direct path を
  維持することを固定。
- `fresh_hit_serves_index_without_provider_walk`
  （`tests/library_cache.rs`）— browse+search の fresh hit
  で provider call counter が不変、`search.clear` の
  Normal re-list も walk しない。
- `forced_refresh_rewalks_within_ttl`（同 file）—
  `browse.refresh` が browse/search 双方の index を TTL
  内で re-walk する。
- `cursor_continuation_serves_from_index_without_provider_
  walk`（同 file）— 66 entry index の view page 継続が
  provider call を増やさない。
- `offline_refresh_serves_offline_cached_snapshot` /
  `transient_refresh_serves_stale_snapshot`（同 file）—
  TTL 経過後の provider offline/transient で
  `offline-cached`/`stale` coverage tag + snapshot entries
  を typed に投影し fault を立てない。
- `denied_refresh_is_typed_fault_and_retires_index`
  （同 file）— `permission-denied`/`auth-expired` が
  snapshot lane に collapse せず typed fault になり、
  cache entry が retire される。
- `uncached_backend_preserves_direct_browse`（同 file）—
  `cache: None` で全 listing gesture が provider へ届く
  現行動作。
- `provider_switch_isolates_cache_keys`（同 file）—
  provider id 別の cache key 分離。
- `credential_replacement_retires_principal_catalog`
  （同 file）— resolver 交換で principal catalog が
  retire され次の Normal fetch が re-walk。
- `project_reload_rebind_keeps_cache_handle`（同 file）—
  `project.new` 後の backend rebind で `Arc<LibraryCache>`
  が生存し fresh hit を継続。
- `provider_id_for_root` unit tests（`synvelis-app`
  `src/library_provider.rs`）— distinct root → distinct
  id・canonical spelling 収束・legacy 固定 id 非再利用。

### Non-goals（cache lane・deferred 継続）

- preview byte の `LibraryCache` 経由・verified 化 —
  ALIB-03/#87 領域のまま deferred。
- `SYNVELIS_LIBRARY_CACHE_DIR` 未設定時の cache 無し
  direct 動作は現行維持 — cache 有効化は明示 opt-in で、
  open 失敗は typed diagnostic を残して direct fallback
  する（browse を不可用にしない）。
- OS credential store・実 credential 変更の検知 —
  synvelis#91。
- `run-app-native`/`sv_os_real` interactive lane —
  Coordinator gate。

## ALIB-05 targeted import recovery lane（2026-12-13 追記 / synvelis#89 interrupted-import recovery）

process 中断後に durable import manifest だけが残る import を、
ユーザーが explicit `import_id` target で回収できるようにする
slice。`synvelis-library` が strict recovery-read API を持ち、
workspace/app はその validated intent を adopt して既存の
deterministic `import:<tagged-import-id>` ledger key と
job/commit split で retry/rebase を実行する。worker や queued
job を再起動時に自動 resume しない。

### Rules（targeted recovery lane）

- Rule: `synvelis-library::read_import_recovery(store,
  import_id)` は durable manifest を 1 件だけ strict に読み、
  format version・embedded import id・target/reserved clip id・
  stage と digest/byte length・publish evidence・pin 内で検査
  できる digest/size consistency を検証する。`object_identity`
  は provider-opaque であり、sha256 形でも digest evidence に
  再解釈しない。live fetch では pin・`FetchClaims`・
  `FetchReceipt` の object identity の byte-for-byte equality
  を強制し、manifest serde は unknown field を fail-closed に
  拒否する。missing/corrupt/foreign-id/unknown-format/IO は
  typed error であり、receipt や commit を捏造しない。返す
  `ImportRecovery` は reserved ids を含む validated manifest を
  保持し、`intent()` は import id・`PinnedAssetRef`・target・
  expected revision をそのまま運び、新しい pin を mint しない。
  `import_verified` も manifest 消費境界で同じ validation を
  実行し、Published+ resume の commit 前には参照 blob bytes を
  再読して digest/byte length を再検証する。already-applied
  replay も reuse receipt の前に同じ検証を行い、missing blob
  は staged bytes から repair して再検証し、bitrot は typed
  failure にする。この再読は retry/commit ごとに O(blob size)
  の cost として残る。
- Rule: `import.retry` の optional `import_id` は additive な
  explicit target。省略時は従来どおり同 process の memory-only
  pending intent にだけ効く。`import_id` を持つ retry/rebase は
  manifest strict read に成功したときだけ pending intent を
  adopt する。strict read は pin が客観的に検査できる digest/
  size の矛盾も拒否する。`import.rebase` は
  pending intent が無くても explicit target の manifest intent
  を adopt できるが、same ledger key が non-Done の間は
  `in-flight` で拒否され、受理済み rebase を worker の古い
  in-memory manifest が上書きしない。already applied import は
  rebase しない。
- Rule: provider は manifest pin の
  `intent.source.asset.provider` から解決する。registry に無い
  provider は typed `unknown-provider` であり、選択中 provider
  や他 provider への fallback をしない。retry 中に provider
  `pin` を再度呼ばず、完了済み stage を redo しない。
- Rule: app は既存の `import:<tagged-import-id>` ledger key、
  begin/dedup/epoch セマンティクス、job pipeline を使う。
  同一 key の in-flight retry は `in-flight` dedup で二重
  worker を起こさない。already-applied import の retry は
  idempotent reuse receipt のみを返し、project mutation を
  重複させない。schema v18 の `AppliedImport.commit_revision`
  に記録がある reuse receipt はその元の commit revision を
  示す。pre-v18 legacy row では revision は unknown/null であり、
  現在の live revision や manifest base revision + 1 を元の
  commit revision と偽らない。
- Rule: `syn.library.imports` は single recoverable import を
  推測しない。wire contract を test で pin できる範囲に限り、
  各行へ `recovery:{manifest_valid,targeted_retry,
  targeted_rebase,rebase_required,job_in_flight}` を additive に
  投影する。strict read に失敗した行は `manifest_valid:false`・
  `targeted_retry:false` であり、UI/consumer は別行の import id
  を推測代入しない。既存 ViewSpec の generic retry button は
  legacy untargeted action のままとし、restart 後に単一 row へ
  target を推測補完しない — 実行 target は consumer が
  `syn.library.imports` の explicit `import_id` から供給する。
- Rule: restored terminal は typed のまま。manifest が無い・
  corrupt・foreign-id・unknown-format・provider missing の
  retry は typed failure で終わり、project revision・asset/
  source/clip 数・receipt/commit を変えない。restored job の
  resumability は lenient row presence ではなく strict recovery
  read の成功にだけ依存する。corrupt manifest を持つ restored
  non-commit/commit-pending job は `Recoverable` または
  `Cancelled{resumable:true}` を主張せず、valid な
  `cancelled{resumable:true}` の restored import だけが explicit
  targeted retry を受け付ける。

### Examples（targeted recovery lane、headless）

- `publish_interruption_targeted_retry_recovers_once_without_repin`
  — publish 中断を temp-dir store/session reassembly で再現し、
  restored `recoverable` から targeted retry がちょうど 1 回
  `committed-live` に収束する。ids/digest/byte length、asset/
  source/clip 数、provider `pin`/`open_pinned` counter（新 pin
  なし）を assert する。
- `manifest_without_sidecar_job_is_job_null_and_targeted_retry_converges`
  — durable manifest はあるが `library-jobs.json` sidecar entry が
  無い再開で `syn.library.imports` が `job:null` を返し、target の
  無い retry が recoverable row を推測せず typed `malformed` で
  終わること、その後の targeted retry が commit に収束する。
- `stale_reopen_targeted_rebase_then_retry_commits_once` —
  pending-commit restore が live revision 変更後に typed
  `stale-revision` へ落ち、explicit targeted rebase が manifest
  revision を live に書き換え、targeted retry がちょうど 1 回
  commit する。
- `restored_resumable_cancelled_import_accepts_explicit_targeted_retry`
  — restored `cancelled{resumable:true}` が explicit targeted retry
  で `committed-live` に収束する。
- `invalid_recovery_manifests_fail_typed_without_receipt_or_commit`
  — missing/corrupt/foreign-id/unknown-format manifest がそれぞれ
  `manifest-missing`/`manifest-corrupt`/`manifest-foreign-id`/
  `manifest-unknown-format` に写像され、project revision・asset/
  source/clip 数が不変。
- `missing_pin_provider_is_unknown_provider_without_fallback` —
  pin が指す provider を registry から外した再開で typed
  `unknown-provider` になり、fallback provider の pin/open を
  呼ばない。
- `same_key_targeted_retry_dedups_in_flight_without_duplicate_worker`
  — in-flight targeted retry への同 key retry が `in-flight`
  dedup になり、ledger entry と commit が 1 つに留まる。
- `inflight_rebase_is_rejected_and_post_done_rebase_still_converges`
  — non-Done job に対する rebase が manifest を書き換えず
  `in-flight` で拒否され、worker が stale terminal に落ちた後の
  rebase+retry だけが commit に収束する。
- `restored_noncommit_job_with_corrupt_manifest_is_not_resumable` /
  `restored_commit_pending_job_with_corrupt_manifest_is_not_resumable`
  — save 時点では non-Done だった job・parked commit-pending job の
  manifest を corrupt にして再開すると、restored terminal は
  `failed{interrupted}` で `recoverable`/resumable を主張しない。
- `already_applied_targeted_retry_only_reuses_receipt` —
  committed manifest への targeted retry が project を再変更せず
  `reused:true` receipt を返す。unrelated edit で live revision
  が進んだ後でも、schema v18 row の receipt revision は記録済み
  の元の commit revision を示し、legacy row では unknown/null
  を示す。
- `recovery_read_returns_the_validated_manifest_intent` /
  `recovery_read_has_typed_missing_corrupt_foreign_and_unknown_format_failures`
  / `recovery_read_rejects_pin_digest_and_size_mismatches` /
  `first_import_rejects_provider_object_identity_mismatch`
  （`synvelis-library/tests/import.rs`）— strict read が validated
  manifest の reserved ids/digest/byte length を保持しつつ pin・
  target・expected revision を intent へ再構成し、failure 分類・
  unknown field fail-closed・pin digest/size mismatch・live
  object identity mismatch を library 層で固定する。
- `published_manifest_cannot_substitute_another_valid_blob` /
  `published_blob_bitrot_is_reverified_before_commit` —
  Published+ resume が valid な別 blob を指す digest 差替えを
  strict validation で拒否し、manifest と blob path が一致して
  いても bitrot した bytes を commit 前再検証で拒否する。
- `manifestless_replay_after_gc_reuses_verified_blob_and_recorded_revision`
  / `manifestless_replay_after_gc_repairs_missing_blob_before_reuse_receipt`
  / `manifestless_replay_after_gc_rejects_bitrotted_blob` —
  committed staging GC で manifest が無い replay でも、reuse
  receipt 前に blob bytes を検証し、missing blob は repair、
  bitrot は成功 receipt にしない。
- `pre_v18_applied_import_migrates_to_unknown_revision_and_replay_stays_honest`
  （`synvelis-library/tests/import_recovery.rs`）— pre-v18
  `AppliedImport` row は migration で `commit_revision=None` に
  なり、live revision や manifest base revision + 1 を元の
  commit revision として再構成しない。

### Guarantees / Non-goals（targeted recovery lane）

- 上記契約は headless な store/session reassembly で
  Pass-measured。real process kill、実 OS window/GUI、実
  provider/network/credential、v5 real-data は実行しない
  （synvelis#114/#91/#86 deferred）。
- queued/running worker の auto-resume、runtime `job.cancel`
  wire、`ImportIdConflict`/`SourceChanged` の「import as new
  id/new pin」製品判断は対象外。
- `run-app-native`/`sv_os_real` interactive lane は本 slice では
  実行しない（Coordinator gate）。

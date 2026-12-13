---
id: "IMPL-Sv89Alib05Mw2JobProjection01"
type: "impl"
status: "in-progress"
title: "ALIB-05-MW2 — LibraryJobLedger の ViewSpec job 投影（key/kind/state/stage/progress/terminal + job_key cancel addressing）（synvelis#89 LIB-IMPORT-07 multiple windows）"
created: "2026-12-13"
updated: "2026-12-13"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/89"
  changes:
    added:
      - type: "file"
        path: "docs/impl/ir/alib-05-mw2-job-projection.md"
    modified:
      - type: "file"
        path: "crates/synvelis-workspace/src/library_ui.rs"
      - type: "file"
        path: "crates/synvelis-app/src/ui_ops.rs"
      - type: "file"
        path: "crates/synvelis-app/tests/common/library.rs"
      - type: "file"
        path: "crates/synvelis-app/tests/library_browser.rs"
      - type: "file"
        path: "crates/synvelis-app/tests/library_native_mount.rs"
      - type: "file"
        path: "docs/test-specs/alib-05-browser-import-ux.md"
      - type: "file"
        path: "evidence/sv89/verification.md"
      - type: "file"
        path: "evidence/sv89/acceptance-ledger.md"
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements:
    - "docs/impl/ir/alib-05-import-jobs.md"
    - "docs/impl/ir/alib-05-native-mount.md"
  implemented-by: []
  depends-on:
    - "docs/impl/ir/alib-05-import-jobs.md"
    - "docs/impl/ir/alib-05-native-mount.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/test-specs/alib-05-browser-import-ux.md"
    - "evidence/sv89/verification.md"
    - "evidence/sv89/acceptance-ledger.md"
  refines:
    - "docs/impl/ir/alib-05-import-jobs.md"
  refined-by: []
  derives-from:
    - "docs/designs/asset-library-design.md"
  derived-by: []
  verifies: []
  verified-by:
    - "crates/synvelis-app/tests/library_browser.rs"
    - "crates/synvelis-app/tests/library_native_mount.rs"
    - "crates/synvelis-workspace/src/library_ui.rs"
  references:
    - "evidence/sv89/verification.md"
    - "evidence/sv89/acceptance-ledger.md"
  defers:
    - "https://github.com/scarecrow173/synvelis/issues/114"
    - "https://github.com/scarecrow173/synvelis/issues/91"
    - "https://github.com/scarecrow173/synvelis/issues/90"
    - "https://github.com/scarecrow173/synvelis/issues/86"
  deferred-by: []
---

# ALIB-05-MW2 — `LibraryJobLedger` の ViewSpec job 投影（synvelis#89）

## Summary

app 所有の `LibraryJobLedger` を唯一の進行元として、
`syn.library.view` が返す driver-neutral `ViewSpec` に
job key/kind/view/state/stage/progress/terminal を
deterministic に投影する slice。`library_spec` が
`reconcile_jobs` 後の `jobs_snapshot()` を受け取り、
`library.jobs` panel（`library.jobs.table` + live job 毎の
`import.cancel` button）を spec に含める。runtime job
event → `library_dirty` → mount refresh の既存経路で、
attach 済み全 Asset Library window が fresh spec を受け取り、
job を spawn していない view/window でも同じ job を
`job_key` 単位で観測して cancel addressing を失わない。
browse/selection/pin/import surface 等の view-local state
は従来どおり view ごとに独立を保つ。

## Context

MW1 lane（`two_windows_concurrent_imports_commit_one_and_
stale_the_other`）で 2 window が同一 `syn.library.jobs`
ledger を読むことは固定済みだったが、`ViewSpec` 自体は
job を一切運ばなかった — window が job の進行を見るには
`syn.library.jobs` op を別途 poll する必要があり、spec
上の cancel affordance も存在しなかった。ALIB-05-MW2 は
「app-owned job ledger を唯一の進行元にして、job
key/kind/state/stage/progress/terminal を driver-neutral
Browser projection と 2-window/headless mount へ
deterministic に投影する」ことを要求する
（synvelis#89 `LIB-IMPORT-07 multiple windows` 残件の
View projection 側）。

## Implementation

### Changes

- `crates/synvelis-workspace/src/library_ui.rs`:
  `library_spec(model, jobs: &[LibraryJobWire])` に
  signature を拡張し、children に `jobs_panel(jobs)` を
  `import_panel` と `drag_panel` の間へ追加した。
  `jobs_panel` は `library.jobs` panel に
  `library.jobs.table`（columns: `key`/`kind`/`view`/
  `state`/`stage`/`progress`/`terminal`、1 行 1 job）と、
  `state != Done` の各 job に対する
  `library.job.cancel.{job_key}` `ButtonSpec`（action
  `import.cancel`、params `{"job_key": <job_key>}`）を
  並べる。`job_key` は `:` を含むため button key は
  job 毎に一意で spec validation（duplicate key/command
  owner 拒否）を通る。helper は `job_tag`（serde の
  kebab-case wire tag を cell 語彙に再利用 — `syn.
  library.jobs` wire との drift を構造的に防ぐ）、
  `job_progress_label`（`done/total detail`、report 前は
  `—`）、`job_terminal_label`（typed terminal の compact
  表現 — `committed-live rev={r} reused={u}`・`cancelled
  resumable={b}`・`stale-revision expected={e}
  actual={a}` 等、full typed terminal は
  `syn.library.jobs` wire が正本）。`mod tests` の
  determinism unit test の call site を `library_spec
  (&m, &[])` に更新。
- `crates/synvelis-app/src/ui_ops.rs`: `op_library_view`
  が `reconcile_jobs` 後に `views.jobs_snapshot()` を
  取り、`library_spec(model, &jobs)` へ渡す。reconcile→
  snapshot→spec の順序は `syn.library.jobs` op と同じ
  discipline で、parked commit が spec に stale な
  `commit-pending` を残さない。
- `crates/synvelis-app/tests/common/library.rs`:
  serialized `ViewSpec` JSON を再帰 walk する
  `spec_nodes` と、`library.jobs.table` の `key` column で
  `job_key` 行を引き cancel button の params を返す
  `spec_job`（panic 版）/`spec_job_opt`（poll 用
  non-panicking 版）を追加。done job は cancel button を
  持たないため params は `Option`。
- `crates/synvelis-app/tests/library_browser.rs`:
  `spec_projects_ledger_jobs_for_non_spawning_view` を
  追加 — 非 spawning view の spec が同一 ledger row
  （`kind=import-submit`・`state=running`・`stage=
  materializing`・`progress="3/5 materializing"`・
  `terminal="—"`・`view`=ledger view）と `{"job_key":…}`
  params を持ち、view2 の `state.import` は `idle` の
  まま。view2 から spec params merge の `import.cancel`
  が `cancel-requested` → `done`/`cancelled
  resumable=true` に収束し、両 spec が terminal row を
  投影（done は cancel 無し）。
- `crates/synvelis-app/tests/library_native_mount.rs`:
  `refresh_library_mount` helper（`shell.library_view_
  spec` を再読して `applied` と diff、変化時に fresh
  spec を返す）と 2 test を追加。
  `two_windows_observe_same_job_and_cancel_cross_view`
  （default/uitest 両 lane）は 2 view・2 window・
  provider/locator 分離で、view A の gated import submit
  後に両 window の refresh 済み spec が byte-identical
  な job row と等しい cancel params を持つこと、view B
  の `library_intent` cancel が `result_ok` で terminal
  push が両 mount に `done`/`cancelled resumable=true`
  を届けること、view-local 隔離（provider selection・
  locator containment・import surface）を固定する。
  `uitest_adapter_pushes_job_projection_to_all_
  library_mounts`（`#[cfg(feature="uitest")]`）は
  `SynvelisTestApp` + 2 `PendingMount`（`MountSpec::
  Library`）で `push_spec` 記録を取り、win_a submit →
  両 mount の最新 push が running row を持つまで
  bounded wait → win_b の push spec params で cancel →
  両 mount の terminal push を bounded wait する。event
  駆動は production と同じ `driver.inject` +
  `driver.pump` 経路を使う（`on_event` 直叩きは
  FakeDriver の Ready bookkeeping を bypass して
  `post_event` が backlog に滞留するため）。

### 設計判断と却下案

- **jobs は `LibraryViewState` ではなく `library_spec`
  の別引数**: ledger は view 横断の app 所有 state で
  view model の一部ではない。`LibraryViewState` に
  混ぜると per-view copy が生まれ「全 window が同一
  ledger を読む」契約が崩れ、view 閉鎖時の ledger 残存
  （`view_close_leaves_job_in_ledger`）とも矛盾する。
  spec builder が jobs を独立引数で受けることで、
  spec の shared half（job 投影）と view-local half
  （browse/selection/pin/import/drag）を構造的に分離
  した。
- **cancel は table row ではなく sibling `ButtonSpec`**:
  `TableSpec.rows` は `CellValue` のみで interactive
  要素を持てない。job 毎に `library.job.cancel.{job_key}`
  の一意 key で button を並べ、action `import.cancel` +
  params `{"job_key":…}` で既存の command decode
  （`LIBRARY_TARGET` の params-admitting target）に
  そのまま乗せる — spec 側に新しい addressing 機構を
  作らない。
- **`done` job に cancel affordance を出さない**:
  terminal 後の cancel は ledger 側で意味を持たず、
  押せるが効かない button を spec に残すと UI が死んだ
  操作を提示する。live（`state != Done`）のみ描画。
- **progress/terminal cell は compact label**: spec cell
  は識別可能な要約（`3/5 materializing`・`cancelled
  resumable=true`）に留め、typed terminal の全文は
  `syn.library.jobs` wire が正本。spec を第二の ledger
  wire にしない。
- **push 経路は既存 `Event::Job`→`library_dirty`→mount
  refresh を再利用**: job event が dirty を立て、
  adapter が `MountSpec::Library` 毎に `syn.library.view`
  を再読して spec 差分を push する機構は MW1 時点で
  存在した。MW2 が変えたのは spec の中身だけで、
  event→dirty→refresh→push の配線には手を付けていない
  — これが「deterministic に全 attach window へ届く」
  保証の根拠。

## Verification

- `library_browser.rs`:
  `spec_projects_ledger_jobs_for_non_spawning_view`
  （default/uitest 両 lane）が非 spawning view の spec
  job row・cancel addressing・terminal 投影・view-local
  import surface 隔離を固定。
- `library_native_mount.rs`:
  `two_windows_observe_same_job_and_cancel_cross_view`
  （default/uitest 両 lane）が 2 window の identical spec
  row・cross-view cancel・terminal push・view-local
  隔離を固定。
  `uitest_adapter_pushes_job_projection_to_all_
  library_mounts`（uitest lane）が実 adapter push 経路
  越しの全 mount 投影を固定。
- `library_ui.rs` unit test の determinism assert が
  `library_spec(&m, &[])` で spec 決定性を維持。
- lane 記録は `evidence/sv89/verification.md` の
  ALIB-05-MW2 section、受入写像は
  `evidence/sv89/acceptance-ledger.md` の MW2 section を
  参照。

## Deferred / Out of scope

- 実 OS window・実 GPUI mount の描画・実 provider/
  network/credential・v5 real-data — synvelis#114/#91/
  #86 deferred のまま。headless Pass を実 GUI 受入に
  昇格しない。
- `run-app-native`/`sv_os_real` interactive lane —
  Coordinator gate（NotRun）。
- 汎用 `job.cancel` wire・ledger の永続化/recovery —
  synvelis#643 系の別 slice（`docs/impl/ir/alib-05-
  jobs-ledger-residual.md`・`alib-05-pending-commit-
  replay.md`）。
- spec の jobs panel の visual 刷新（progress の
  アニメーション・virtual scroll 等）— driver-neutral
  `ViewSpec` の静的投影のみ。
- docs index（docs 配下の README.md）の更新 —
  Coordinator が統合時に整備する。

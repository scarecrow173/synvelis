# VCS-W06 残件 — production seam 最小再現と別 Issue 報告

synvelis#760 の残件 2 lane（production automatic `OnCommit`→Render attach、input boundary / `input_writer` oracle）について、既存 composition/test harness で構成できるかを production `src/` のみを対象に調査した。結論として両 lane とも production に必要な seam が存在せず、test/fixture 境界では前進できない。不足 seam を最小再現として特定し、[#953](https://github.com/scarecrow173/synvelis/issues/953) と [#954](https://github.com/scarecrow173/synvelis/issues/954) として起票した。

## 対象と範囲

- Synvelis SHA: `82754f9561262285c888b6357f926693b726c621`（branch `scarecrow173/sv760-input-oncommit`、`origin/main` HEAD と同一）
- Ruviform SHA (`Cargo.lock`): `e1fea42ac38632cf3ee6bf7286bbe53fa1f4ffb9`
- OS: Microsoft Windows NT 10.0.26300.0, arch X64
- 本台帳は静的な production 経路調査の記録であり、runtime/test の再実行 evidence ではない。既存の実行 evidence は [final-matrix](../final-matrix/ledger.md) と各 slice 台帳を正本とする。
- `GUI-L2`、`EXT-L3`、macOS/Linux OS-L1、`VCSW-FAULT-06-OS-AUDIO` は本調査でも Pass にしない。両 lane の verdict は引き続き Deferred / NotRun。

## 調査方法

- `crates/*/src/` の production code のみを対象とし、`tests/` の hand-built graph や test 内 port 接続を production 経路の証拠にしない。
- 各 lane の oracle が要求する production 経路を file/type 単位で追い、seam の有無を確認した。

## Lane 1: production automatic `OnCommit`→Render attach

oracle: production app の自動 `OnCommit` から Render attach まで確認（[final-matrix](../final-matrix/ledger.md) Case 表）。

### 現状の production 経路

| 構成要素 | 状態 | 根拠 |
| --- | --- | --- |
| VCS Commit 起動面 | なし | `syn.vcs.*` op は `syn.vcs.view` / `syn.vcs.visual` の read-only History / Visual Diff のみ（`crates/synvelis-app/src/ui_ops.rs` の `op_vcs_view` / `op_vcs_visual`）。`GitVcsProvider` は `VcsHistoryBackend` としてのみ bind（`crates/synvelis-app/src/app.rs` の `bind_vcs_backend`）。Stage/Commit/Push の write provider は test のみが呼ぶ。CLI / gateway に VCS commit capability なし |
| Commit→Render bridge | なし | `CommitEvent` / `TriggerReport`（`crates/synvelis-render/src/policy/trigger.rs`）を commit receipt から生成して `JobOrchestrator` / `JobScheduler` へ dispatch する production 経路が存在しない。`synvelis.render.*` gateway intent は明示的 render 要求のみ |
| render port | fail-closed | production host（`crates/synvelis-cli/src/host.rs`）は `JobSystem::headless()` を注入。`JobScheduler::headless()` は全 port fail-closed（`crates/synvelis-render/src/render_job/scheduler.rs`）。実 executor / artifact store / manifest registry の production wiring なし |
| Attach | typed Unavailable | `WorkspaceRenderDispatch` の `RenderAction::Attach` は `Unavailable("external manifest attach is not wired in this slice")`（`crates/synvelis-workspace/src/render_dispatch.rs`） |

### 不足 seam（最小再現）

oracle を実行可能にするには次の production 実装が前提となる。いずれも W06 の test/fixture/evidence 境界を越える feature 実装である。

1. production VCS commit surface — GUI op / CLI command / gateway op のいずれかで Stage→Commit を実行し commit receipt を得る経路。
2. commit receipt → `CommitEvent::Committed` → `TriggerReport` → `JobOrchestrator` / `JobScheduler` の自動 bridge。
3. 実 render ports — fail-closed でない executor / artifact store / manifest registry の production wiring。これがないと attach の evidence を生成できない。
4. `RenderAction::Attach` の production wiring — 現状は typed `Unavailable` を返す。

既存の `vcsw_rcp_01_commit_render_contract_composition`（`crates/synvelis-workspace/tests/vcs_w06_composition.rs`）は実 Git commit・`CommitEvent`・`JobOrchestrator`・`InMemoryArtifactStore` を test 内で接続した contract 検証であり、上記 production seam のいずれも代替しない。

### verdict

**Blocked / Deferred / NotRun** — production implementation（[#953](https://github.com/scarecrow173/synvelis/issues/953)）が前提。headless contract Pass を production automatic の証拠に転用しない。

## Lane 2: input boundary / `input_writer` oracle

oracle: 外部入力 production graph で write/merge 非干渉を確認（[final-matrix](../final-matrix/ledger.md) Case 表）。

### 現状の production 経路

| 構成要素 | 状態 | 根拠 |
| --- | --- | --- |
| graph input boundary | 空 | ruviform `typed/compile.rs` の `collect_boundaries` は processor-less `NodeKind::Source` output のみを graph input として収集する。`synvelis-player/src/` 全体で `NodeKind::Source` の出現は 0。`lower_semantic`（`crates/synvelis-player/src/routing_lower.rs`）は playback を `NodeKind::Processor`、出力を `NodeKind::Sink` としてのみ emit し、production-composed graph の `PreparedPlan.inputs` は常に空 |
| audio input / capture feed | 存在するが routing graph 未接続 | production には device audio input 経路がある。`Device::open_input_stream`（ruviform `ruviform-audio-core/src/device.rs`）を `InputSession::open`/`add`（`crates/synvelis-recording/src/input.rs`）が clock domain 検証付きで束ね、app の `syn.recorder.start`（`RecorderOwner::start`、`crates/synvelis-app/src/recording.rs`）が `preflight` → project session/stream 登録 → `StagingArea`/`StreamWriter` → stream start を行う。capture PCM の行き先は staging file → `commit_session` の project media（Take/Source）であり routing graph ではない。`synvelis-recording` と `crates/synvelis-app/src/recording.rs` から `RoutingRt`/`RoutingEngine`/`input_writer` への参照は 0 |
| monitor PCM の RT graph 搭載 | 設計上対象外 | `crates/synvelis-app/src/monitoring.rs` は「実 Device/Capture/Software Monitor の PCM 経路は本 slice の対象外 — `MonitorAdapter` のミックスや RT graph 搭載は行わない」と明記する。monitoring は authored 宣言と latency 投影のみ |
| `input_writer` driver | なし | `RoutingRt::input_writer` は公開 seam（`crates/synvelis-player/src/routing_engine.rs`）だが production `src/` からの呼出しは 0。既存 test（`vcs_w06_rt.rs`、`monitor_rt_*.rs`、`tim03_*` 等）は hand-built graph に Source node を置いて bind しており、production lowering 経路の証拠ではない |

### 不足 seam（最小再現）

oracle を実行可能にするには、既存の recording/capture input 経路を routing graph の input boundary へ接続する production 実装が前提となる。

1. graph input boundary の定義 — input source（既存 recording/capture feed の再利用または専用 live input）を `NodeKind::Source` boundary node として lowering が emit し、`PreparedPlan.inputs` に現れる経路。既存 `InputSession`/`RecorderOwner` の責務（capture→staging→media commit）との分界を設計する（#18 execution graph / #115 RCD-01 との関係を含む）。
2. feed → `RoutingRt::input_writer` を駆動する production driver — callback thread で graph input へ PCM を供給する経路。

### verdict

**Blocked / Deferred / NotRun** — production implementation（[#954](https://github.com/scarecrow173/synvelis/issues/954)）が前提。recording/capture の audio input concept は存在するが routing graph の `NodeKind::Source` boundary・`PreparedPlan.inputs`・`input_writer` driver へ未接続であるため、hand-built graph での `input_writer` Pass を production graph の証拠に転用しない。

## まとめ

| lane | oracle | 観測 | verdict | 報告先 |
| --- | --- | --- | --- | --- |
| production automatic `OnCommit`→Render attach | production app の自動 `OnCommit` から Render attach まで確認 | production に commit 起動面・自動 bridge・実 render port・Attach wiring が存在しない | Deferred / NotRun | [#953](https://github.com/scarecrow173/synvelis/issues/953) |
| input boundary / `input_writer` | 外部入力 production graph で write/merge 非干渉を確認 | recording/capture の audio input 経路は存在するが routing graph の `NodeKind::Source` boundary・`PreparedPlan.inputs`・`input_writer` driver へ未接続 | Deferred / NotRun | [#954](https://github.com/scarecrow173/synvelis/issues/954) |

両 lane は production seam の実装完了後に再判定する。#760 の PR は `Refs #760` に留め、全 acceptance 未達のままとする。

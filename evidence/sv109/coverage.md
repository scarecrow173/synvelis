# SF-06 Cross Gate — Coverage Map（監査スナップショット）

Issue [#109](https://github.com/scarecrow173/synvelis/issues/109) の各 SF-* / SF06-* / EX-* ケースについて、現行 HEAD でどの Fixture / Oracle / 実装に接続されているかを一覧化した監査用スナップショット。2026-11-15 版（SHA `86715f9a`、ruviform `fd1d4d5f`）を 2026-12-11（SHA `0ff4906d`、ruviform `b2526842`）へ更新した。更新の主因は RCP-04 semantic→selection 統合（`rcp_selection_integration.rs`）・RCP-07 cross-gate fixture（`rcp07_gate.rs`）・TIM-03/04 一式・monitor/rcd 系 fixture の merge により、旧版で NotRun だった headless 部分が実測可能になったことである。

凡例:

- **✅ 実装済**: headless/実装レーンで fixture が接続済みで pass
- **◐ 部分的**: 一部レーンのみ接続、残りは NotRun/Deferred
- **NotRun**: fixture 未接続、または外部依存で実行不可
- **Deferred**: 設計上後続 Issue / Gate へ明示的に延期

## 計測環境

| 項目 | 値 |
| --- | --- |
| synvelis HEAD | `0ff4906d661aba6da670fb163f9ae63886fa183b` |
| ruviform rev | `b252684211675b7bcc1f5cfd0a0611f7858d9165` |
| 監査日 | 2026-12-11 |
| 前回スナップショット | 2026-11-15 / `86715f9a` / ruviform `fd1d4d5f`（PR #415） |
| 台帳の先行版 | `evidence/reports/sf-06-cross-gate-ledger.md`（2026-11-10 / `255307e` / ruviform `0f5b5737`、PR #248） |

## Fixture / Oracle 一覧（現行 HEAD で存在確認済み）

| Fixture / Oracle | パス | カバー範囲 |
| --- | --- | --- |
| SF-06 Domain Oracle | `crates/synvelis-project/src/sf06_oracle.rs` + `crates/synvelis-project/tests/sf06_oracle.rs` | SF-MODEL-01..07 fault fixture 8 系統・persisted invariant checker・v5→v6 migration oracle |
| SF-01 Routing Fixture | `crates/synvelis-project/tests/routing_sf01.rs` | SF-MODEL-01/02 routing 意味論 |
| SF-02 Validation Fixture | `crates/synvelis-project/tests/sf_02.rs` | SF-VALID-01..08 typed reject（port capability generation 含む） |
| SF-03 Activation | `crates/synvelis-player/tests/sf03_*.rs`（sf03_l0..l7, sf03_render 等 15+ ファイル） | SF-ACT-01..09 publish/QueueFull/last-good/stale plan/epoch/RT fault matrix |
| SF-04 Probe | `crates/synvelis-player/tests/sf04_*.rs`（sf04_s1..s9 等） | SF-PROBE-01..09 signal flow probe |
| SF-05 Signal Flow | `crates/synvelis-app/tests/sf05_signal_flow.rs`, `sf05_probe_share.rs`, `crates/synvelis-workspace/tests/sf_05.rs`, `sf_05_s2.rs` | SF-UX 系 headless 部分・probe share |
| SF-XR-01 Send/Channel | `crates/synvelis-player/tests/sf_xr_01.rs` | SF-XR-01 persisted strip/send authority・channel-map consent matrix |
| SF-06 Send Path PCM | `crates/synvelis-player/tests/sf06_send_path_pcm.rs` | SF-VALID/SF-ACT PCM 層（sidechain/send return の実 PCM） |
| RCP-04 Resolver | `crates/synvelis-player/tests/rcp_04.rs` | RCP semantic→selection 契約: ex01 missing plugin blocks main、ex02 topology/sidechain、ex03 artifact resolve、ex04 epoch/plugin restore、ex05 stale publish/queue full/reconcile/delivery gate |
| RCP-07 Gate | `crates/synvelis-render/tests/rcp07_gate.rs` | RCP-GATE-01..07 recipe key/cache identity/closure invalidation/GC/branch/adopt/ondemand |
| RCP Selection Integration | `crates/synvelis-workspace/tests/rcp_selection_integration.rs` | semantic→selection→engine 実配線: rcp_ex01..ex05（missing plugin・topology edge・artifact・epoch・stale selection never publishes） |
| TIM-03 Timing | `crates/synvelis-player/tests/tim03_*.rs`（tim03_process_boundary, loop_boundary, driver_loop_boundary, session_wiring, routing_clock_restart, capability_matrix, dynamic_tempo_matrix, attach_wiring, request_plan） | SF-ACT-06/07・SF-PROBE-07・SF-VALID-07 補強: stale generation zero delivery・clock restart・capability consent・process boundary |
| TIM-04 Plugin State | `crates/synvelis-player/tests/tim04_*.rs`, `crates/synvelis-render/tests/tim04_*.rs` | SF-XR-05/SF-COMPAT-04 補強: strict/standard export・plugin state evidence・L1 artifact lane（ignored by default） |
| Monitor / RCD | `crates/synvelis-player/tests/monitor*.rs`, `rcd_04_midi_phrase_boundary.rs`, `crates/synvelis-render/tests/rcd_04_rt_comp_pcm.rs`, `crates/synvelis-project/tests/rcd_02_blob_digest.rs`, `rcd_04_*.rs` | SF-XR-02/03・SF-COMPAT-04 補強: monitor route/punch/epoch、RT comp PCM=offline export、blob digest |
| CTL-02 / Nonfinite | `crates/synvelis-player/tests/ctl_02.rs`, `nonfinite_output.rs` | SF-VALID 補強: control path・non-finite output fail-closed |
| SV571/SV572 Port Binding | `crates/synvelis-project/tests/sv571_rebind_port_binding.rs`, `sv572_port_capability_generation.rs` | SF-VALID-02 補強: port rebind・capability generation |

## ケース別マッピング

### SF-MODEL-01..07 — ✅ 実装済（T0）

| Case | 接続先 | 備考 |
| --- | --- | --- |
| SF-MODEL-01..07 | `sf06_oracle.rs`（6 test）+ `routing_sf01.rs` + `sf_02.rs` | persisted invariant checker・fault fixture 8 系統・v5→v6 migration oracle。全 pass（2026-12-11 再確認） |

### SF-VALID-01..08 — ✅ 実装済（T0/T2）

| Case | 接続先 | 備考 |
| --- | --- | --- |
| SF-VALID-01..06 | `sf_02.rs` typed reject 群 | revision/capability generation/port binding |
| SF-VALID-02 multiplicity/capability | `sf_02.rs` + `sv571_*` + `sv572_*` | 旧版 Partial → sv571/sv572 merge で headless 十分 |
| SF-VALID-07 stale target | `sf_02.rs` + `tim03_prov_stale_generations_zero_delivery` + `tim03_rcr_01` | stale generation zero delivery を engine 層でも確認 |
| SF-VALID-08 PCM 層 | `sf06_send_path_pcm.rs`（3 test）+ `ctl_02.rs` + `nonfinite_output.rs` | sidechain/send return PCM・non-finite fail-closed |

### SF-ACT-01..09 — ✅ 実装済（T2 headless）

| Case | 接続先 | 備考 |
| --- | --- | --- |
| SF-ACT-01..05 publish/QueueFull/last-good/stale plan/epoch | `sf03_l*.rs` 群 + `sf06_send_path_pcm.rs` + `rcp_04.rs` ex05 + `rcp_selection_integration.rs` rcp_ex05 | PlanReconciler（`rcp/reconcile.rs`）が stale publish 拒否・queue full last-good・reconcile mismatch・delivery gate を契約化。engine 層は `sf03_l4_09_rapid_publishes_superseded_and_queue_full` |
| SF-ACT-06 rapid revision・device/plugin restart | `sf03_l*.rs` + `tim03_rcr_*.rs` + `tim03_session_wiring.rs`（stale provenance・generation swap・queue full typed） | 旧版は runtime engine 待ちで Deferred → RCP-04/TIM-03 merge で headless 到達 |
| SF-ACT-07 plugin param・stale event wrong-target | `tim03_process_boundary.rs`（param event ordering・stale transport generation）+ `tim03_request_plan.rs`（stale generations zero delivery・foreign dispatch refused） | |
| SF-ACT-08/09 RT fault matrix | `sf03_l2_*` fault taxonomy + `rcp07_gate*.rs` + `rcp_04.rs` ex05（queue full/retire/plugin restore/epoch） | RCP-GATE-01..07 で recipe key・closure invalidation・GC・branch/adopt を網羅 |

### SF-PROBE-01..09 — ✅ 実装済（T2 headless）

| Case | 接続先 | 備考 |
| --- | --- | --- |
| SF-PROBE-01..06 | `sf04_*.rs` 群（s1..s9） | signal flow probe 全般 |
| SF-PROBE-07 Clock/Epoch/Latency alignment | `sf04_s3/s7/s9` + `tim03_rcr_*`（clock restart epoch）+ `tim03_session_wiring.rs` | epoch 連続性を routing clock restart で補強 |
| SF-PROBE-08 first-drop/root-cause | `sf04_*` + `sf05_probe_share.rs` | 診断 semantics は headless 範囲で接続済み |
| SF-PROBE-09 | `sf04_*` + `sf05_signal_flow.rs` | |

### SF06-RCP-01 — ◐ headless 契約は接続済み、実機 lane は NotRun

MultiPort/Sidechain/R1→R3/RT Fault Matrix に RCP-GATE fixture を接続し「誤 Main 出力・Control 世代誤配達・RT blocking/alloc/IO = 0」を要求するケース。2026-11-15 版では一律 NotRun だったが、以下の merge により headless 契約部分は実測可能になった:

| 要求 | 接続先 fixture | 判定 |
| --- | --- | --- |
| MultiPort | `rcp_04.rs` ex02（multiout every port covered・sidechain input pinned・send return boundary）+ `rcp_selection_integration.rs` rcp_ex02（topology edge kinds: sidechain/send/return/chain） | ✅ headless |
| Sidechain | `rcp_04.rs` ex02 + `sf_02.rs`（sidechain join strip output→processor key）+ `sf06_send_path_pcm.rs` | ✅ headless |
| R1→R3 stale publish | `rcp_04.rs` ex05（rapid edits never activate stale plan・out-of-order publish rejected・reconcile detects drift）+ `rcp_selection_integration.rs` rcp_ex05（stale selection never publishes）+ `sf03_l4_09` + `tim03_rcr_*` | ✅ headless |
| RT Fault Matrix（QueueFull/last-good/plugin restore/epoch） | `rcp_04.rs` ex05（queue full and retire failure retain last good・plugin restore failure and epoch change block）+ `rcp07_gate.rs` RCP-GATE-01..07 | ✅ headless 契約 |
| 誤 Main 出力 = 0 | `rcp_04.rs` ex01（missing plugin no artifact blocks main playback）+ `rcp_selection_integration.rs` rcp_ex01 | ✅ headless |
| Control 世代誤配達 = 0 | `rcp_04.rs` ex05 reconcile + delivery_gate + `tim03_prov_stale_generations_zero_delivery` + `tim03_node_stale_transport_generation_zero_delivery` | ✅ headless |
| RT blocking/alloc/IO = 0 | 契約層は `rcp_04.rs`/`rcp07_gate.rs` で fail-closed を確認。実測（blocking/alloc/IO 計測）は RT lane | ◐ 実測は NotRun |

**残 NotRun**: 実 RT thread での blocking/alloc/IO 実測、実 OS GUI 経由の publish、native plugin 実機 lane。これらは #114（OS GUI）・#176（native plugin）・#115（real device）に依存し、本 worktree 単独では実行不可。

### SF-XR-01..05 — ◐ 部分的

| Case | 状態 | 接続先 |
| --- | --- | --- |
| SF-XR-01 Send/Channel-map | ✅ headless | `sf_xr_01.rs`（2 test）: persisted strip/send authority・ParameterTargetId gain 正本・serialization/undo・lower_semantic source-map/GraphSpec・mute prune・CreateSend channel-map consent matrix + commit atomicity。実 channel 変換 DSP は NotRun |
| SF-XR-02 RCD-01/03 monitor | ◐ | `monitor.rs`/`monitor_engine.rs`/`monitor_rt_node.rs`（route/punch/epoch/low-latency）headless 済み。実 device monitor lane は #115 待ちで NotRun |
| SF-XR-03 RCD-02/04 comp/record | ◐ | `rcd_02_blob_digest.rs`・`rcd_04_comp_cas.rs`・`rcd_04_midi_phrase_boundary.rs`・`rcd_04_rt_comp_pcm.rs`（RT comp PCM = offline export bit-exact）headless 済み。実 record/comp GUI lane は NotRun |
| SF-XR-04 TIM-01/02 PPQN×SMF | ◐ | `tim_01_*`/`tim_02_ppqn_smf` cross-golden 存在。Beat/SourceNative/Comp/MIDI Tick の SF graph + Note Chase 全経路は部分的 |
| SF-XR-05 TIM-03/04 | ◐ | `tim03_*.rs`（9 ファイル）・`tim04_*.rs` headless 済み。#127/#128 OPEN のため real-device/plugin-state lane は NotRun |

### SF-UX-01..08 — ◐ GUI 依存で大半 NotRun

headless で検証可能な部分のみ `sf05_signal_flow.rs`/`sf05_probe_share.rs`/`sf_05.rs`/`sf_05_s2.rs` に接続。実 OS GUI lane は #114 待ちで NotRun。

### SF-XG-01..05 — NotRun（GUI/外部依存）

クロスゲート統合 GUI ケース。実 OS GUI・consumer lane が必要で #114/#219/#294 系に依存。RF #219/#294 は CLOSED 済みだが synvelis 側 GUI fixture は未整備。

### SF-COMPAT-01..06 — ◐ 部分的

| Case | 状態 | 接続先 |
| --- | --- | --- |
| SF-COMPAT-01..03 | ◐ | `sf_02.rs`/`sf03_*`/`sf04_*` の headless 部分のみ |
| SF-COMPAT-04 Raw Record/Monitor/PDC/Offline | ◐ | `monitor*.rs` + `rcd_04_rt_comp_pcm.rs` + `tim04_offline_export*.rs`（strict/standard・event program・latency decode budget・parallel branches）headless 補強。実機 PDC/record lane は NotRun |
| SF-COMPAT-05/06 | NotRun | 外部 consumer/GUI 依存 |

### EX-001〜020 — ✅ マッピング済み（Gate A/B/C は NotRun）

`evidence/sv18/` ledger で Pass（部分）マッピング済み。EX-* は最終 Gate A/B/C で実機統合実行が必要で、現時点では headless fixture 接続のみ確認。

## #114 Case 対応表（OS/RT/GUI）

| #114 case | 現行接続先 |
| --- | --- |
| publish/stale/queue-full | `rcp_04.rs` ex05 + `rcp_selection_integration.rs` rcp_ex05 + `sf03_l4_09` |
| sidechain/send/return | `rcp_04.rs` ex02 + `sf06_send_path_pcm.rs` + `sf_xr_01.rs` |
| monitor/record/comp | `monitor*.rs` + `rcd_04_*` + `tim04_*` |
| plugin state strict/standard | `tim04_plugin_state.rs` + `tim04_rcp01_state_projection.rs` |
| offline export | `tim04_offline_export*.rs` |
| stale generation zero delivery | `tim03_prov_*` + `tim03_node_stale_*` + `tim03_rcr_*` |

## 外部・Deferred 一覧（2026-12-11 時点）

| 項目 | 状態 | 根拠 |
| --- | --- | --- |
| SF06-RCP-01 実 RT/OS/plugin lane | NotRun | #114/#176/#115 OPEN。headless 契約は接続済み |
| EX-001〜020 Gate A/B/C | NotRun | 最終 gate で実機統合が必要 |
| Windows L2/L3 | NotRun | #114 OPEN |
| Ruviform #219/#294 | ✅ CLOSED | consumer 側は解決済み。synvelis 側 AudioLens consumer fixture は未整備 |
| Ruviform #307/#308/#309 | ✅ CLOSED | real-machine lane は synvelis #126/#127/#128 系に依存 |
| AudioLens consumer | Deferred | 別リポジトリ consumer 側 Issue |
| SF-XR-02..05 real-device lane | NotRun | #115/#126/#127/#128 OPEN |
| SF-XG-01..05 | NotRun | GUI/外部依存 |

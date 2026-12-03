---
title: "design: sv659 closeout reassessment — 照合設計"
status: draft
---

# sv#659 closeout reassessment — 照合設計

## 目的

Issue #659 の close 判定を、現行 main の証拠に基づいて行う。新しい検証 lane や proof の実装はしない。

## 入力

照合に使った入力は次のとおり。

| 入力 | 役割 |
| --- | --- |
| Issue #659 本文 | acceptance rows の正本 |
| `docs/designs/issue-659-verification-redesign.md` | Property 分類・境界・slice 設計・Recovery ordering 必要性判定の正本 |
| `docs/specs/formal-verification.md` | selective Kani コマンド・bound・接続条件・転用禁止の正本 |
| `docs/test-specs/issue-659-verification-redesign.md` | 検証設計の正本 |
| `evidence/sv659/verification.md` | slice 別実行記録の正本 |
| `evidence/sv659/authorization-boundary-matrix.json` | GW/GP verdict matrix の正本 |
| `evidence/sv659/inventory.json` | Property 一覧の補助証跡 |
| `evidence/sv659/formal-proof-runs.jsonl` | proof invocation の実行記録 |
| `evidence/sv659/mutation-runs.jsonl` | mutation oracle の検出能力記録 |
| `evidence/sv659/cost-mutation-matrix.json` | cost 比較の補助証跡 |
| merged PR #666〜#809 | 後続 slice の統合履歴 |

## 方法

照合は次の手順で行った。

1. acceptance rows を 5 行に分け、それぞれに verdict を付ける。
2. matrix の全行を分類し、Required formal proof / PT十分 / BE Deferred / representative bounded proof に分ける。
3. Recovery ordering model の必要性判定と実施状況を確認する。
4. inventory/matrix/rerun method/skill/cost matrix/Sync Commit の同期状態を確認する。
5. blocking row を最小単位で特定する。

## 判定

**close 不可。** blocking rows は次の 4 件。

| ID | blocking row |
| --- | --- |
| B-01 | `K-RJ-01 replay_journal_contract_bounded`（recording replay 分類契約）— solver 未完了 |
| B-02 | `K-GJ-01 replay_contract_bounded`（gateway replay 分類契約）— solver 未完了 |
| B-03 | Recovery/操作順序 ordering model — model 未作成・未実走 |
| B-04 | cost/rerun/spec/skill/evidence/Sync Commit の同期 — inventory/matrix/skill 不整合、peak memory 未計測、cause classifier 未実装 |

## 主要な観測

### Journal / CRC32 / session

- `K-RJ-02`/`K-RJ-03`/`K-RJ-04`/`K-GJ-02`/`K-GJ-03` は 300s VT budget 内で Pass。
- `K-RJ-01` と `K-GJ-01` は baseline/final とも外部停止、cause class `solver`、Verification Time 未取得。これが AC3 と AC12 の NotRun の直接原因。

### Authorization

- GW-P01/P04/P05/P06 は wire scan bounded proof + 公開 parse PT で `Pass*`。
- GP-P01/P02/P03/P04/P05/P12 は selective bounded proof + 公開 PT/conformance で `Pass*`。
- GP-P08/P09/P10 は Required候補として representative bounded domain で `Pass*`。
- PT十分行（GW-P07/P09、GP-P06/P07）と BE Deferred 行（GW-P02/P03/P08、GP-P11）を分離した。
- これらはすべて bounded/local lane であり、serde/raw JSON 全域、BTreeSet internals、Dynamic/Snapshot、並行 revoke/commit、durable ordering、transport 認証、認可製品全体を含まない。

### Recovery / 操作順序

design §8 は TLA+ または同等の ordering model が必要と判定済み。しかし CP1〜CP7 を atomic action へ写した model、仮定、有限状態 bound、実行証跡は存在しない。`K-RJ-04` の session finite SM Pass は上位操作順序・crash recovery の代替ではない。

### 同期状態

- `inventory.json` の `kani_proofs: 16` は現行 source の 22 件と不一致。budget/scope/create 系の grouped row が欠けている。
- `authorization-boundary-matrix.json` の GP-P04/P05 は未定義の `selective_kani` を参照し、GP-P09 は create target selective Kani の rerun method を参照していない。
- `.agents/skills/verify-synvelis/SKILL.md` は journal/wire scan 中心で、GrantPolicy/budget/scope/create の selective harness 群を網羅していない。
- 統合 cost comparison は slice 11〜14 を含まず、peak memory は全般 `unmeasured`。
- runner full cause classifier は未実装。
- Sync Commit は slice 8〜14 で更新されていない。

## 次に dispatch すべき slice 候補

| 優先度 | slice 候補 | 閉じる blocking row |
| --- | --- | --- |
| 1 | `sv659-recovery-ordering-model` | B-03 |
| 2 | `sv659-recording-replay-proof-decomposition` | B-01 |
| 3 | `sv659-gateway-replay-proof-decomposition` | B-02 |
| 4 | `sv659-verification-sync-cleanup` | B-04 |
| 5 | `sv659-formal-runner-observability` | B-04 |

lease 候補と検証 lane の詳細は `evidence/sv659-closeout-reassessment.md` の「次に dispatch すべき concrete slice 候補」を参照する。

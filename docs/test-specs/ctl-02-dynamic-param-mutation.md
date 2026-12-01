---
id: "TSPEC-ctl02-dynamic-param-mutation"
type: "test-spec"
status: "proposed"
title: "CTL-02 動的パラメータ変更の検証仕様"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  verifies:
    - "docs/specs/ctl-02-dynamic-param-mutation.md"
    - "docs/designs/ctl-02-dynamic-param-mutation.md"
---

# CTL-02 動的パラメータ変更の検証仕様

## Rules

無効化を scan の成功に依存させない。拒否された target がブロックされるだけでなく、PCM に反映されず、別インスタンスの出力や dispatch 記録も変わらないことを確認する。

## Examples

| 行 | レイアウトと操作 | 判定条件 | CLAP / VST3 fixture |
|---|---|---|---|
| 基準 | A: `[0,1]`、初期 token を発行 | 左 gain 1.5、右は別インスタンスの gain 1.25 | Pass / Pass |
| N1/N2 | B: `[0,2]`、同名 ID 2 の正例後に旧 ID 1 の書き込み | `ParamRemoved`、左の ID 2 gain 2.0 を維持 | Pass / Pass |
| N3 | C: `[0,1,2]`、元の ID 1 の書き込み | `CapabilityGenerationMismatch`、左 gain 2.0 を維持 | Pass / Pass |
| N4 | C: 別の Stable Parameter が得た新世代の ID 1 token | 左 gain 2.5、旧 token は依然拒否 | Pass / Pass |
| N5 | 未列挙 ID 99 を指す Stable Parameter | `UnknownParam`、左 gain 2.5 を維持 | Pass / Pass |

左右に別のソースを入力する。両インスタンスが実処理したブロックだけを PCM 判定に使い、正例は遷移区間を除く。`mise run test-pc-c4-l1` が両 ABI の正規入口、`mise run test synvelis-player --test ctl_02` が scan 失敗の回帰入口である。実行結果は [証跡](../../evidence/sv122/dynamic-param-mutation.md) に記録する。

## Guarantees

Failed scan 後は `Invalidated`、待機キュー空、書き込み拒否を確認する。実 ABI では sibling の gain 1.25 を全区間で維持し、誤配信値の dispatch 観測がないことを確認する。

## Non-goals

Stable Parameter の入口は raw ID だけを含む plan を生成しないため、bridge の `NoTokenForParam` を直接注入する試験は別境界である。VST3 標準動的変更、CLAP capability 昇格、RT 証明、製品最終受入はここで判定しない。

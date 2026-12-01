---
id: "TSPEC-Tim04OfflineExport01"
type: "test-spec"
status: "approved"
title: "TIM-04 offline export decode budget test spec"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/764"
  verifies:
    - "docs/specs/tim-04-offline-export.md"
    - "docs/designs/tim-04-offline-export.md"
---

# TIM-04 offline export decode budget test spec

## Rules

- 出力範囲は range と tail で決まる。decode と drive には graph latency を加える。
- 予測は合流点で上流の最大値を使い、compile 後の値と一致する必要がある。
- no-host、non-`Verified`、compile 時の遅延不一致は publish しない。

## Examples

| Case | 判定 | Windows x86_64 |
| --- | --- | --- |
| 48 kHz stereo、latency 524288、range `0..4096`、tail `Known(4096)`、block 8192 | WAV を reopen し、出力 8192 frames の全 PCM を位置ベースの oracle と比較する。終端 PCM は旧予算以降の入力で変わる。 | Pass |
| 524288 と 2048 の枝が合流し、直列に `OnePole` 23 が続く | export で合計 524311 を確認する。全 node 加算の 526359 では compile 後の照合を通らない。 | Pass |
| 予測 1、compile 2 | Compile の Graph failure。processor を実行せず publish しない。 | Pass |
| 既存の no-plugin、`OnePole`、`Delay`、no-host、non-`Verified` | `l2_e2e` と `sf03_render` の回帰を実行する。 | Pass |

## Guarantees

統合 test は public export API、実 WAV decode/encode、独立した reopen 経路を使う。実行結果は [検証記録](../../evidence/sv764/verification.md) を参照。

## Non-goals

実 plugin ABI、AC2、AC3、AC4、GUI、3OS 製品受入の判定には使わない。

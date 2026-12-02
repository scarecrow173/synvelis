---
id: "TSPEC-Tim04OfflineExport01"
type: "test-spec"
status: "approved"
title: "TIM-04 offline export decode budget and event program test spec"
created: "2026-12-02"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/764"
  verifies:
    - "docs/specs/tim-04-offline-export.md"
    - "docs/designs/tim-04-offline-export.md"
---

# TIM-04 offline export decode budget and event program test spec

## Rules

- 出力範囲は range と tail で決まる。decode と drive には graph latency を加える。
- 予測は合流点で上流の最大値を使い、compile 後の値と一致する必要がある。
- no-host、non-`Verified`、compile 時の遅延不一致は publish しない。
- event program は frozen snapshot の semantic chain processor に scope され、render 前に install/seek/play が完了する。
- frame-base 不一致、control seam 不在、seek/play staging rejection は destination を作らず typed error で停止する。
- 空の program slice は install/seek/play を送らず、従来の export 挙動を維持する。
- real plugin control/state を持つ offline connection は scoped attestation を持ち、runtime digest が一致しなければ render 前に停止する。
- AC4 の real ABI PCM oracle は source PCM と event gain law から独立計算し、WAV readback 自身を正解にしない。

## Examples

| Case | 判定 | Windows x86_64 |
| --- | --- | --- |
| 48 kHz stereo、latency 524288、range `0..4096`、tail `Known(4096)`、block 8192 | WAV を reopen し、出力 8192 frames の全 PCM を位置ベースの oracle と比較する。終端 PCM は旧予算以降の入力で変わる。 | Pass |
| 524288 と 2048 の枝が合流し、直列に `OnePole` 23 が続く | export で合計 524311 を確認する。全 node 加算の 526359 では compile 後の照合を通らない。 | Pass |
| 予測 1、compile 2 | Compile の Graph failure。processor を実行せず publish しない。 | Pass |
| range start 64、gain program frames 137/2048/5000、values 0.375/0.875/0.5 | headless plugin が観測した最初の transport が frame 64・`Playing`、delivery が独立 oracle の 137/2048/5000 と param id/value に一致する。 | Pass |
| 空の event program slice | export は完了し、event delivery がない。 | Pass |
| plan frame base 96 kHz、control frame base 48 kHz | `InvalidTransportProgram`。render せず destination なし。 | Pass |
| control seam を返さない host への program | `TransportProgramInstall`。render せず destination なし。 | Pass |
| bounded control queue で install と Seek は入るが Play が入らない | `TransportProgramSeekPlay`。render せず destination なし。 | Pass |
| 既存の no-plugin、`OnePole`、`Delay`、no-host、non-`Verified` | `l2_e2e` と `sf03_render` の回帰を実行する。 | Pass |
| attestation digest が range start 0 のまま、runtime range start 64 | `OfflineTransportDigestMismatch`。render せず destination なし。 | Pass |
| control/state を持つ connection が attestation を返さない | `OfflineAttestationMissing`。render せず destination なし。 | Pass |
| attestation plugin version が binding と異なる | `OfflineAttestationScope`。render せず destination なし。 | Pass |
| VST3/CLAP `test_stateful`、48 kHz stereo、block 8192、lookahead 64、latency 524288、gain events 137/2048/5000 | production scan/load/instantiate/activate/start/attach と full export API。publish 済み 8192 frames が独立 PCM oracle と bit-exact。 | Pass |

## Guarantees

統合 test は public export API、実 WAV decode/encode、独立した reopen 経路を使う。event program test は in-process headless plugin endpoint と ruviform plugin bridge の control seam を使い、delivery の absolute frame、param id、normalized value、最初の transport position/status を独立 oracle と照合する。実行結果は [検証記録](../../evidence/sv764/verification.md) を参照。

## Non-goals

headless test double の Pass は event-install と AC3 gate contract の証拠であり、real ABI/scoped offline equivalence の証拠ではない。AC4 の Pass は fixture scope（48 kHz stereo、8192-frame block、lookahead 64、latency 524288、live input なし、`test_stateful` L1）に限定し、市販 plugin、ABI 一般、GUI、3OS 製品受入の判定には使わない。frame 137/2048/5000 の AC2 fixture は PCM の正しさではなく schedule delivery contract を検証する。

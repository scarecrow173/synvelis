---
id: "TSPEC-Tim02PpqnSmfAppCross03"
type: "test-spec"
status: "proposed"
title: "TIM-02 PPQN × SMF app cross-chain test spec"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  verifies:
    - "docs/specs/tim-02-ppqn-smf-app-cross.md"
---

# TIM-02 PPQN × SMF app cross-chain test spec

## Purpose

app の公開 op を組み合わせたときに、project の編集グリッドと
SMF 固有の tick を混同しないことを検証する。

## Feature

Format 1 / division 480、3 track、2 channel、tempo 2 件、
CC64 3 件、NoteOn/Off 2 対を持つ固定 SMF を使う。
clip は fixture setup で配置する。import・PPQN 変更・保存・再読込・
書出し・再 import と `syn.project.info` は実 app op で実行する。

## Rules

- `set_ppqn` は source-native document、MIDI source と clip の playback を維持する。
- export の明示値と省略値は、応答と実ファイルの両方で照合する。
  同一 division では全 event が exact、誤差ゼロ、unsupported event はない。
- 保存後に PPQN を未保存で変え、reload が保存済み PPQN・clip・source を復元することを確認する。

## Examples

| Case | Oracle | Windows headless |
| --- | --- | --- |
| Exact 960 → 480 | clip anchor 3840 → 1920、extent 1920 → 960 | Pass |
| Exact 960 → 1000 | anchor 37 を `invalid_params` で拒否し、revision と live project が不変 | Pass（負例） |
| Round / Floor 960 → 1000 | anchor 37 → 38（ceil/nearest は 39）、extent 1920 → 2000 | Pass |
| Save / reload | 未保存の PPQN 960 を破棄し、保存済み PPQN・clip・source を復元 | Pass |
| Explicit / default export | 両 chain で Format 1 / 480、変更前・変更後・再読込後の bytes が一致 | Pass |
| Reimport | 新 source ID、document 全体と note tuple `(key, velocity, start, len)` が一致 | Pass |

実行結果は [証跡](../../evidence/sv126/tim02-ppqn-smf-app-cross.md) に記録する。

## Guarantees

この fixture では source-native skip と event 順序を、公開 op の応答・
実ファイル・同一 live project の比較で確認する。Exact 拒否は負例の成功であり、
不正確な変換が成功したことを意味しない。

## Non-goals

実 OS MIDI、GUI、ABI、RT/Offline MIDI の配送、Format 0 の横断検証、
AudioLens f64、統合 CI と製品受入は別 gate とする。

## Risk

この検証を外すと、app が project PPQN を既定の export division に使っても、
project 層の cross-golden と個別 op テストだけでは見逃し得る。

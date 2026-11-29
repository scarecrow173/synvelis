---
id: "SPEC-afm127xQw8Ln2KrTyVzM2"
type: "spec"
status: "approved"
title: "TIM-03 automation/frame-offset finite matrix"
created: "2026-11-30"
updated: "2026-11-30"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/127"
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
  related: []
  refines: []
  refined-by: []
  derives-from: []
  derived-by: []
  verifies: []
  verified-by: []
  references: []
  defers: []
  deferred-by: []
---

# TIM-03 automation/frame-offset finite matrix — Spec

## 目的

Issue #127 TIM-03 のうち、production composition/routing/control surfaceと real VST3/CLAP `test_gain` を通した automation/frame-offset finite matrix を独立 PCM oracleで固定する。本 slice は Issue #127 の partial implementationであり、TIM-04 state、precision certification、interior command scheduling、GUI-L2/EXT-L3、3OS、AudioLensを受け入れたことにしない。

## 要求

1. VST3/CLAPそれぞれについて、`W=100/128/256` と in-window offset `0/1/100/last` の有限行列を実行する。`last=W-1` と明記し、`W=100, offset=100` は valid cellへclampせず typed invalid/out-of-window negative として記録する。
2. automation入力は production project/automation path（`AddParameterTarget`/`AddAutomationLane`/`WriteAutomationRegion`）と `control_apply_transport` automation tickだけを使う。direct endpoint injection、runner bypass、caller-supplied `TransportInfo`、test-only child seeding、child argv/envによる値注入を禁止する。
3. 各 valid rowで single eventの frame-offset 適用、same-parameter ordered events、異なる frame offsetの複数 event、production plan/ledger orderを観測する。same-instant duplicateまたは同一window内複数same-parameter eventを production modelが表現できない場合は Unsupported とし、fake evidenceで埋めない。
4. independent PCM oracleは locked ruviform `test_gain` law（`plain=normalized*2`、default `1.0`、event offset inclusiveのsample-accurate application）から計算する。reported gain、runner自身の期待値、観測PCMからの逆算を expectationに使わない。
5. 2つの measurement blockについて全 stereo sampleを比較する。activation/lookahead/transport-chase prefixを除外する場合はその規則を evidenceに明記し、transition自体を除外しない。
6. head public transport command（`Seek(0)`/`Play`）と automation tickの共存を記録する。`test_gain` が transportを消費しないため、非干渉だけを判定し、interior transport ordering/plugin-side transport precisionの証拠にしない。
7. runner/fixture/staged fixture pathとSHA-256、ruviform resolved revision、OS/architecture、ledger `call_start/frame_offset/reconstructed physical frame`、plan snapshot、PCM比較数を machine-readable evidenceへ残す。artifact missing/hash mismatch/zero test/全ignored/skipは Passにしない。
8. canonical lane `mise run test-tim03-automation-frame-matrix` は test-only runnerを buildし、artifact-dependent integration testを serialに実走する。

## 判定

- Pass: ledger上の `call_start + frame_offset` が期待 physical frameと一致し、両 measurement blockの全比較sampleが independent lawと tolerance `1e-6` 内で一致する。
- Fail: production pathまたはfixture lawに反する観測があり、環境/artifact原因ではない。
- Unsupported: 現行 production automation modelがcellを表現できない。
- NotRun: typed invalid/out-of-window cell、または依存する検証を実行できなかった。
- InfrastructureFailure: artifact/toolchain/OS環境の失敗で product verdictを構成できない。

## 非スコープ

production arbitrary interior seek/tempo/param scheduling seam、same-window multi-event automation implementation、precision certification、TIM-04 state、fault matrix、GUI/Native Dock、EXT-L3、macOS/Linux runtime、3OS CI、AudioLens cross-consumer、ruviform pin/vendor/Cargo.lockの変更、docs index再生成。

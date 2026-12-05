---
id: "SPEC-sv122ac1matrix0001"
type: "spec"
status: "approved"
title: "sv122 AC1 Pan/Mute/Solo binding matrix 仕様"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/122"
  implements: []
  implemented-by:
    - "docs/designs/sv122-pan-mute-solo-binding-matrix.md"
  verified-by:
    - "docs/test-specs/sv122-pan-mute-solo-binding-matrix.md"
  references:
    - "evidence/sv122/pan-mute-solo-binding-matrix-verification.md"
---

# sv122 AC1 Pan/Mute/Solo binding matrix 仕様

## 目的

Issue #122 AC1 の partial sliceとして、Fader/Pan/Mute/Solo/SendLevel の canonical `ParameterTargetId` が endpoint write/commit、projection/readback、Undo/Redo、Save/Reload、automation lane evaluation/reload をまたいで変わらないことを headless matrix で固定する。Send create failure の atomicity と成功 Send create の正当な 1 Undo も固定する。

## Rule: target identity

GUI、automation、save、undo は同じ persisted `ParameterTargetId` を参照し、raw parameter id、send ordering、UI-local cache を正本にしてはならない。projection は base・automation・評価値を区別して示す。

## Rule: Pan first explicit use

Pan は seed しない。canonical target は `ProjectOp::SetStripPan` など production op による初回明示利用で ensure される。fixture が手動 `AddParameterTarget` で discover/ensure を隠してはならない。

## Rule: boolean roles

Mute/Solo は canonical Boolean target 経由で toggle され、表示専用の第二状態を作らない。Off/Read mode の既存契約は変更しない。

## Rule: SendLevel row

SendLevel は `SendConfig.gain_target` に対応する driver-neutral row として deterministic target key で扱う。raw id や send ordering から target を推測しない。

## Rule: Send atomicity

Send create failure は orphan target/connection/config と undo entryを残さない。成功した Send create は 1 RoutingTransaction/1 Undo で target/connection/config ごと巻き戻る。

## 非対象

AC2/AC3、実 GUI-L2、実 plugin ABI/OS、AudioLens、2Window、Realtime/Offline の最終受入は対象外。DSP 音声出力や plugin 最終配送証明へ headless evidence を転用しない。

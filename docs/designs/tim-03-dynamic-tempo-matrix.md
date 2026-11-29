---
id: "DESIGN-tm03De127DynMatrix"
type: "design"
status: "approved"
title: "TIM-03 dynamic tempo edit matrix"
created: "2026-11-29"
updated: "2026-11-29"
owners: ["scarecrow173"]
relations:
  realizes: ["docs/specs/tim-03-dynamic-tempo-matrix.md"]
---

# TIM-03 dynamic tempo edit matrix 設計

## 責務境界

永続プロジェクトの編集は `ProjectController` と `ProjectOp` に置く。プロジェクトの tempo snapshot と project PPQN の検証・コンパイルは `compile_project_musical_transport` が担い、完全な `PlanMusicalTransport` だけを `ParamDispatch` に渡す。`ParamDispatch::refresh_musical_plan` は既存プランの event position、payload、source sequence、transport-generation binding、staged MIDI を保持したまま新しい plan generation を install する。テストはこの production path を fake plugin endpoint まで通し、固定 960 PPQN fallback や test-only の tempo 合成を行わない。

## 有限化

full Cartesian product は状態数が大きく、独立した責務を単一の巨大行列へ混ぜると失敗時の原因が分かりにくい。そこで行列を 3 層に分解し、各層の代表点を明示する。

1. `boundary_refresh` 12 行: window 100/128/256 frames × event offset 0/1/100/last。window=100/offset=100 は範囲内へ clamp せず、次 block head の意味論として 3 window 目で判定する。
2. `transport_state_edit_position` 24 行: stopped/paused/playing × linear edit position（前・一致・後）9 行、seek target が edit の前後 6 行、loop region に対する edit position（前・内・後）9 行。再生中の位置は連続値なので、120 BPM・48 kHz・project PPQN 480 で 1 tick=50 frames となる代表点に離散化する。
3. generation/sequence/PPQN/unsupported 10 行: generation-bound event の stale suppression、連続 edit、undo、redo、undo 後分岐、PPQN 480→960 exact change、PPQN mismatch fail-closed、remove/update unsupported。

loop wrap そのものの physical-call 幾何は既存 frame/boundary matrix の責務であり、本 slice では loop region に対する編集位置関係を代表点で扱う。連続 BPM・位置・frame は無限なので、境界へ最も敏感な 0/1/last、中間代表 100、musical position の前後一致を選ぶ。

## 編集適用位置

現行 production player seam の `refresh_musical_plan` は `install_plan(due=0)` を次 callback head へ送る。したがって dynamic edit 自体の arbitrary interior frame 適用はこの行列の positive にしない。0/1/100/last の軸は refresh 後の同一 plan に保存された MIDI/parameter event の process-start-relative frame offset を意味する。application interior command seam は本 slice の対象外であり、fake/headless pass を app production seam pass に昇格しない。

## fail-closed 方針

PPQN mismatch は typed compile error とした上で production routing と同じく musical source を `None` に落とし、plan から tempo map・PPQN の両方を除く。tempo remove/update は `ProjectOp` に存在しないため、捏造せず Unsupported 行にする。`SetProjectPpqn` は exact reprojection が成立する 480→960 だけを positive とし、近似や黙示変換は使わない。

調査では `PlanMusicalTransport` が persisted snapshot identity、`Arc` identity、revision、PPQN を保持し、`refresh_musical_plan` が event identity を保持することを既存実装で確認した。本 slice で production code の欠陥は見つからず、修正は行わない。

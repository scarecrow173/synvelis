---
title: "spec: sv659 closeout reassessment — close 判定仕様"
status: draft
---

# sv#659 closeout reassessment — close 判定仕様

対象: Issue #659「Journal/Authorization/Recovery の Property-driven 形式検証 redesign」の closeout 再評価。本書は close 判定の語彙と受入行の読み方を固定する。新しい検証 lane の実装仕様ではない。

## 目的

Issue #659 の unchecked acceptance rows について、現行 main（評価時点 `4d0933e76551e36a9382416df74daa8c05c7567e`）の matrix・evidence・merged slice を正本入力として再評価し、close 可能かを判定する。close 不可の場合は blocking row を最小単位で示す。

## 語彙

- `Pass`: 記載した lane で実走し、期待条件を満たした。
- `Pass*`: bounded/local/headless lane での実走済みだが、製品全体や接続条件全域の保証ではない。
- `NotRun`: 必要な検証が未実施、未完走、または timeout/environment/resource により証拠が得られていない。timeout を Pass にしない。
- `Unsupported`: 技術的・能力的に非対応であることが明示された行。Required の未実施を Unsupported にしない。
- `Deferred`: 後続へ保留された保証。Required の NotRun を Deferred と呼ばない。

`Pass*` は常に保証の内側（bounded domain、有限射影、代表 truth table）を伴い、製品全体への転用を禁止する。

## acceptance row の読み方

Issue #659 の unchecked rows は次の 5 行である。括弧内は本 reassessment での ID。

1. （AC3）Journal・CRC32・状態遷移から選定した代表的な重要 Property の形式的証明が事前の実用予算内で完了する。
2. （AC6）Authorization の各 Property の必要保証・境界・手法を定義し、Required な形式的検証を実走。Property Test で十分とする場合は理由・残留リスクを記録している。
3. （AC7）Recovery・操作順序のモデル検査の必要性を判定し、Required な検証が完了している。
4. （AC12）Required な形式的証明が Pass し、残る未証明領域を管理している。
5. （AC13）コスト比較・再実行方法・仕様・スキル・証跡・Sync Commit が整備されている。

各行の verdict は次の規則で決める。

- AC3: slice で選定した代表的重要 Property（K-RJ-01/K-GJ-01 を含む replay 分類契約、K-RJ-02/K-RJ-03/K-RJ-04/K-GJ-02/K-GJ-03）について、すべてが 300s Kani Verification Time 予算内で `VERIFICATION:- SUCCESSFUL` を示した場合のみ `Pass`。
- AC6: matrix の全 GW/GP 行に必要保証・境界・手法があり、Required 行が実走 Pass、PT十分行に理由と残留リスクがある場合に `Pass*`。bounded/local lane のみのため製品全体の保証ではない。
- AC7: ordering model の必要性判定と、判定された Required model の実走証跡が両方ある場合のみ `Pass`。
- AC12: Required の形式的証明（B-01/B-02/B-03 を含む）がすべて Pass し、残りの未証明領域が matrix/evidence に管理されている場合のみ `Pass`。
- AC13: 統合 cost comparison、peak memory 方針、runner cause classifier、inventory/matrix/rerun method/skill 同期、Sync Commit 更新規則と実値が揃った場合のみ `Pass`。

## close 判定規則

- AC3・AC7・AC12 のいずれかが `NotRun` の場合、Issue は close 不可。
- AC13 が `NotRun` の場合も、それ単独で close 不可。
- AC6 が `Pass*` であっても、bounded/local lane のみで製品全体保証に転用しないことを PR/evidence に明記する。

## 判定結果の正本

判定結果の正本は `evidence/sv659-closeout-reassessment.md` とし、本書は語彙と読み方だけを固定する。evidence 本体に書かれた verdict を本書に複写しない。

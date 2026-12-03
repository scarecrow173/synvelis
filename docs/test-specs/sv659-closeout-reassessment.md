---
title: "test-spec: sv659 closeout reassessment — 検証設計"
status: draft
---

# sv#659 closeout reassessment — 検証設計

## 目的

Issue #659 の close 判定材料として、照合結果が正本入力と矛盾しないことを確認する。新しい proof/model の実走はしない。

## 検証種別

| 検証 | 実施 | 理由 |
| --- | --- | --- |
| Markdown/リンク/パス確認 | 実施 | 本 slice は docs/evidence-only |
| Runtime Verification（`mise run test-formal` 等） | NotRun | 製品・proof/test code を変更しないため実施しない |
| Formal Verification（Kani/TLA+） | NotRun | 再評価であり、proof/model の新規実走を scope に含めない |
| GUI-L2/EXT-L3 | Unsupported | GUI/外部 ABI/実機検証を必要としない |

## 照合チェックリスト

| # | 確認項目 | 確認方法 |
| --- | --- | --- |
| 1 | acceptance rows が Issue 本文と一致する | `gh issue view 659 --json body` |
| 2 | matrix verdict が `authorization-boundary-matrix.json` と一致する | JSON を読み、行ごとの verdict/assurance_kind を確認 |
| 3 | Journal 代表 proof の verdict が `verification.md` と一致する | K-RJ-01/K-GJ-01 の NotRun/cause class solver を確認 |
| 4 | Recovery ordering model の必要性判定が design §8 にある | design を読み、TLA+ または同等 model が必要と判定されていることを確認 |
| 5 | mutation oracle が 12 件すべて killed | `mutation-runs.jsonl` を確認 |
| 6 | inventory/matrix/skill の同期不整合を記録している | `inventory.json` の kani_proofs 件数と現行 source の `#[kani::proof]` 件数を比較 |
| 7 | close 判定が blocking row と整合する | verdict matrix と blocking rows の対応を確認 |

## 補助的確認

- `rg` で `#[kani::proof]` を数えたところ 22 件。`inventory.json` の `kani_proofs: 16` との差異を同期不足として記録した。
- 最新確認 CI は run `47137830747`（`bc61c936`、success）。評価 HEAD `4d0933e7` の必須 CI 証拠ではない。

## 判定結果の正本

判定結果の正本は `evidence/sv659-closeout-reassessment.md` とする。本書は照合チェックリストだけを固定し、evidence 本体に書かれた verdict を複写しない。

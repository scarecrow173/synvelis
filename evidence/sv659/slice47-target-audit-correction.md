# slice47 target-audit freeze sequencing correction

## 事象

`slice47-target-audit.json` は freeze 時点の worktree をそのまま記録したが、freeze の実行順序が slice39 と異なっていた。slice39 では outcomes.rs 編集前に freeze したため `outcome macro invocation absent=True` だったが、slice47 では `crates/synvelis-gateway/tests/formal_journal/trailing/outcomes.rs` へ3 invocation を追加した後・commit 前の worktree で freeze を実行した（`generated_at=2026-12-10T19:39:37Z`、当時の HEAD=`5ca9b012387a7f50f69cff555a137f90318c1a5e`、outcomes.rs は未 commit の dirty 状態）。

このため生成物には次の不正確な記述があった。

- 各 target の `target_validity` が `outcome macro invocation absent=False`
- `hashes_at_freeze.outcomes_rs_sha256` が post-change hash（`F32B2BF25F2F16D2…`）
- `frozen_before_proof_code_change: true`（harness 編集前の freeze ではなかった）

## 訂正内容

- `target_validity` の absent 記述を、base commit `5ca9b012` の outcomes.rs に対する検証結果へ修正した。base 版に `short_tail_outcomes!(p15_t00`・`(p02_t08`・`(p05_t14` は 0 件であり、pre-slice で未分解であったことは `git show 5ca9b012:…/outcomes.rs` で独立に確認できる。
- `hashes_at_base_origin_main` を追加し、5 file の base hash を記録した（outcomes.rs base = `2C44B9075DD9D9CA…`）。
- `frozen_before_proof_code_change` を `false` に訂正し、`freeze_sequencing_note` に実順序を記録した。freeze は harness 編集後・commit 前・全 Kani lane 実行前であった。
- `coverage_baseline.basis` の「新たな historical artifact correction はない」を、本訂正の存在を示す記述へ修正した。

計測値そのもの（freeze 時点の hash、target 選定、regression filter、cost budget）は実測どおり保持し、主張部分のみを訂正した。`slice47-freeze.py` 側も absent 判定を base blob 基準へ修正し、sequencing を正直に記録する実装へ更新した。

## 独立 review での検出

`pstack-swe-2-1-high-ro` の read-only independent review が本件を blocker として検出し、上記訂正で対応した。最終 verdict は `slice47-independent-review.md` を参照。

# slice47 independent review — session subagent

## 実施条件

- review 種別: pstack session subagent による read-only independent review
- profile: `pstack-swe-2-1-high-ro`
- 実行日: 2026-12-10
- 対象: branch `scarecrow173/sv659-slice47` / review 時点 HEAD `21f67b6439c8dcb0ce5076021377eb105e95882b`（commit 列: `0a92eee8` measurement、`26851931` evidence/docs、`21f67b64` correction）
- 再実行ではなく、diff・ledger・artifact・docs disclosure の独立読み取りによる review。Kani/native lane の再実行はしていない。
- 1 回目の review は needs-fix（blocker 3 件）を返し、修正 commit 後に同一観点で再 review して Pass を得た。両 round の内容を本書に記録する。

## verdict

`review verdict: Pass`（修正・再 review 済み）

## findings（1 回目 needs-fix → 解消）

1. **PR body が未実施の review Pass を主張していた** — `slice47-pr-body.md` 生成時点で review 未実施だったため。review memo 作成と verdict 確定をもって解消。
2. **`slice47-target-audit.json` の freeze sequencing が不正確** — freeze が outcomes.rs 編集後・commit 前に実行されていたため、`absent=False`、post-change hash、`frozen_before_proof_code_change=true` が実順序と不一致だった。`21f67b64` で absent を base commit `5ca9b012` の outcomes.rs（`git show` 検証、3 invocation 0 件、sha256 `2C44B907…`）基準へ修正し、`hashes_at_base_origin_main` 追加、`frozen_before_proof_code_change=false`、`freeze_sequencing_note` 記録、`slice47-target-audit-correction.md` を新設した。`slice47-freeze.py` も base blob 基準の判定へ修正済み。
3. **`slice47-matrix.tsv` が 529 行でない** — reviewer checklist の誤り。`slice39-matrix.tsv` も header+9 行の replacement-only 形状であり慣例一致。merged coverage は `slice47-coverage-audit.json` の 529/219/310/0 が正本。

## findings（再 review で確認済みの positive evidence）

- 恒久 code diff は `outcomes.rs` 末尾の `short_tail_outcomes!(p15_t00, 15, 0)`、`(p02_t08, 2, 8)`、`(p05_t14, 5, 14)` の3件追加に閉じる。solver attribute なし、macro 本体・helper・`journal.rs`・CI・mise・依存・docs index README の変更なし。`journal.rs` は payload copy が復元済みで、mutation diff は evidence artifact のみ。
- `formal-proof-runs.jsonl` の slice47 rows は47件: 42 lane context（9 child + 13 base regression + 20 slice20–39 representative）全て `harnesses_matched=1`・`KANI_JOBS=1`、9 child は `proof_verdict=Pass`・`solver=cadical`。3 context が NotRun→Pass の2行構成（`slice47-slice26-representative`、`slice47-p05-t14-first-accepted`、`slice47-slice27-representative`）で、並列実行中の external CBMC timeout を artifact 破棄・serial 再実行で解消した履歴が残る。mutant Fail 1件・postrevert Pass 1件を含む。
- `slice47-coverage-audit.json` / `slice47-final-verify.json` は 529 rows・219 Pass / 310 Required-or-NotRun / 0 Fail、child 9 Pass、`lane_mismatch_count=0`、`mutation_verdict=killed`、`verdict=Pass`。
- mutation `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE47`: baseline native exit 0 → mutant exit 101（native oracle 検出）→ revert byte_equal → postrevert exit 0。Kani は mutant `p02_t08::first_accepted` が Fail（検出）→ postrevert Pass。`mutation-runs.jsonl` verdict=killed。
- `slice47-report.md` は3件の parallel-load external timeout と serial rerun（VT 62.1〜163.4秒）を開示し、`KANI_JOBS=1`・最大2 stream 並列→serial 切替、committed HEAD `0a92eee8` への measurement 固定、dirty_rows が postrevert のみ、short-tail 残 227 件を記録する。
- docs 3件の slice 47 節は証拠と整合（9 Pass、529/219/310/0、T<16 分解、CaDiCaL canonical、K-GJ-01 未完）。
- `crates/synvelis-gateway/tests/proptest-regressions/` は生成物で commit されておらず worktree からも除去済み。

## NotVerified / limitations

- reviewer は gzip raw log を直接伸長できず、raw log 本文の独立検証は NotVerified。`slice47-finalize.py` の機械照合（log marker、exit integer、SHA-256、metadata HEAD、mismatch_count=0）を integrity evidence とする。
- Kani/native lane の再実行は reviewer も worker も行っていない。verdict は記録 artifact に基づく。
- base outcomes.rs の hash・0 件確認は `git show` ベースの検証であり、reviewer 環境では独立再計算できなかった（correction memo 記載の値と整合）。
- `slice47-freeze.py` は訂正後も生成 JSON を byte 一致では再現しない（correction 専用 field を持たない）。freeze artifact は historical であり correction 済みのため blocker としない。
- `ci.yml` は workflow_dispatch 専用で branch CI checks は起動していない。統合検証は merge 後の対象 SHA の CI 証拠に委譲する。

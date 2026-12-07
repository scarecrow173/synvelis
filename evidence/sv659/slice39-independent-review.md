# slice39 independent review — session subagent

## 実施条件

- review 種別: pstack session subagent による read-only independent review
- profile: `pstack-swe-2-1-high-ro`
- 実行日: 2026-12-07
- 対象: PR #924 / branch `feat/659-kgj01-slice39` / review 時点 HEAD `4b44f8bbc4556fd95473f44cd83e0eff8a75cc31`
- 再実行ではなく、diff・ledger・artifact・docs disclosure の独立読み取りによる review。Kani/native lane の再実行はしていない。

## verdict

`review verdict: Pass`

## findings

- Blocker 相当の問題は見つからなかった。correctness、evidence integrity、lease scope、disclosure に needs-fix を正当化する実害はなかった。
- 恒久 code diff は `crates/synvelis-gateway/tests/formal_journal/trailing/outcomes.rs` の `short_tail_outcomes!` 3件追加に閉じることを確認した。helper macro 本体、runner、CI、依存、docs index、solver 設定の変更は観察されなかった。branch 差分全件の独立列挙は reviewer の read-only 環境制約により NotVerified だが、lease scope は別途 `git diff origin/main...HEAD` で worker が機械確認している。
- `formal-proof-runs.jsonl` では新規9 child が `proof_verdict=Pass`、`harnesses_matched=1`、`solver=cadical` であった。slice39 rows は43件で、Pass single-match 42件（9 child、32 regression、post-revert）と mutant Fail 1件に整合した。32 regression の `.exit` はすべて0だった。
- `slice39-coverage-audit.json` と `slice39-final-verify.json` は 523 rows・210 Pass / 313 Required-or-NotRun / 0 Fail、lane mismatch_count 0 を示した。`slice39-matrix.tsv` と `slice39-report.md` も一致した。
- mutation diff は accepted record payload copy を空 slice へ変える内容だった。native は baseline exit 0、mutant exit 101、post-revert exit 0、Kani は mutant exit 1、post-revert exit 0 で、`mutation-runs.jsonl` は `native_detected=true`、`kani_detected=true`、`byte_equal=true`、`verdict=killed` を示した。
- 新規9 child は default CaDiCaL で、Verification Time は最大80.48秒だった。270秒 threshold または external timeout はなく、`cost_spike_children=[]` と一致した。既存 p12_t00 accepted の kissat は slice37 由来で、slice39 での solver 変更ではない。
- 43件の Kani metadata は start/end HEAD が `a1f506ed29d9ba7d0f256360a2ab46af1f3e8577` で、dirty=true は意図的な mutation 系に限られた。evidence/docs-only commit と merge commit を経る fixed-point disclosure は、「final HEAD で lane を実行した」と主張しない形で coherent だった。
- `ci.yml` は `workflow_dispatch` 専用で、branch CI checks が起動していないという disclosure と一致した。

## NotVerified / limitations

- reviewer の read-only 環境では gzip raw log を直接伸長できず、raw log 本文の独立検証は NotVerified。ただし `slice39-finalize.py` は gzip log の成功/失敗 marker、exit integer、SHA-256、metadata HEAD を機械照合しており、mismatch_count は0である。
- `target_oracle_preserved`、`input_domain_preserved`、`helper_changed=false` など一部 coverage audit 字段は hardcode であり、字段そのものは独立な機械証明ではない。実際の恒久 diff 照合では helper/oracle 変更は見つからなかった。
- 実 PR 本文そのものの全文確認は review 時点では NotVerified。PR 本文は review 後に更新する。
- `docs/specs/formal-verification.md` の例示は parent filter を含むため、そのままでは multi-match になり得る。同じ文で exact child harness を明記し、実実行 metadata も exact child filter なので、blocking issue ではない。

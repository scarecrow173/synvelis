Refs #659

## Why
K-GJ-01 の trailing fixed-length short-tail 分解で、slice58 merge 後に Required/NotRun だった T=5 系列（P00〜P19、20 parent）を outcome shard へ置き換える。T=5 系列はこれで完結するが、T=1〜T=4・T=16〜T=18・T=20〜T=24 が残るため Issue #659 は close しない。

## What changed
- `short_tail_outcomes!` macro invocation を20件追加した。helper・oracle・wire format・wire 検査順・production seam・`unwind=48` は変更しない。
- 60 child shard は各 parent の `first_bad_checksum`・`first_sequence_gap`・`first_accepted`。accepted expectation は prefix=FIRST_END（`p00_t05`=20、`p19_t05`=39）・records 1・stop=TornTail。
- coverage accounting は baseline 793/607/186/0（rows/Pass/Required-or-NotRun/Fail、slice58 merged coverage）から 833/667/166/0 へ更新。short-tail 残 87 件、header-only T16〜T19 残 20 件。

## Scope
編集範囲は `crates/synvelis-gateway/tests/formal_journal/`、3件の verification docs、`evidence/sv659/`、mutation の一時的な `journal.rs` 差分だけである。`journal.rs` の恒久 diff はなく、mutation 差分は byte-exact revert 済み。solver attribute・solver 導入・runner・CI・依存・docs index の変更はない。

## Tradeoffs
T=5 系列の対象を cost risk だけで削らず、default CaDiCaL と 300秒 budget を維持した。詳細な全 lane table は 40行制約のため PR 本文へ展開せず、machine-checked な `slice59-lane-ledger.md`・`slice59-lane-audit.json`・`slice59-report.md` を正本とする。

## Blast Radius
影響は Kani harness 追加と証跡・検証 docs に限られる。製品実行経路、wire 契約、Authorization/Recording/Recovery 契約、Sync Commit は変更しない。K-GJ-01 全域、44 byte 超、cap 近傍、file/FS/recovery、製品全体保証は未証明のまま残る。

## Verification
- 検証: synvelis@4463e386992d05e6338804520e58df3475bc684a / Windows x64 host + WSL2 Ubuntu x86_64。VERIFIED_HEAD は lane head（40-hex）。final PR head は evidence/docs-only commit を含むため本ファイルへ自己 SHA を埋め込まず、PR headRefOid を正本とする。
- mise run fmt-check: Pass。mise run check synvelis-gateway: Pass。mise run lint synvelis-gateway: Pass。mise run test synvelis-gateway: Pass。mise run test-formal: Pass。prek: Pass（fmt-aux: Pass）。
- selective Kani: 新規60 child は 60 Pass / 0 Fail / 0 NotRun-or-Missing、45 regression exact filter は ledger で Pass を確認した。全 lane verdict 集計（意図的な mutation 検出 Fail を含む）は `Fail=2, Pass=115`、ledger/raw log/exit artifact の機械照合 mismatch は `0` 件。
- fixed-point: canonical lane は commit 済み measurement surface head `4463e386992d05e6338804520e58df3475bc684a` で実行し、final head まで measurement surface diff は empty。mutation mutant だけが意図的な dirty-worktree measurement。exact command: `git diff --name-only 4463e386992d05e6338804520e58df3475bc684a..HEAD -- crates/synvelis-gateway/src/journal.rs crates/synvelis-gateway/tests/formal_journal/ tools/run-formal-kani.mjs mise.toml mise.ci.toml Cargo.toml Cargo.lock`; output: `empty`。
- mutation: `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE59` verdict `killed`。native `mise run test-formal` と `trailing::outcomes::p19_t05::first_accepted` selective Kani で検出し、byte-exact revert 後の再 Pass を `mutation-runs.jsonl` で確認した。
- cost: 新規60 child で cost spike は残っていない。初回非 Pass lane（`slice59-p14-t05-first-accepted`、`slice59-p16-t05-first-accepted`、`slice59-slice51-representative`）は artifact 保存後の solo rerun で Pass。control 比較・solver probe・solver 変更はない。
- 残件: T=1〜T=4 の short-tail、T=16〜T=18 の header-only、T=20〜T=24 の second-frame。coverage baseline は slice58 merged coverage（793/607/186/0、PR #1010 merge 済み）、freeze は origin/main `ebc1c1ba`。全域 Sync Commit は更新しない。

branch `scarecrow173/sv659-slice59`。統合検証は merge 後の対象 SHA に対する CI/Daily CI 証拠であり、本 PR の local Pass を統合受入へ転用しない。

# slice39 measurement surface / fixed-point provenance

## 結論

slice39 の canonical Kani lane と native lane は、proof harness 変更を含む commit `a1f506ed29d9ba7d0f256360a2ab46af1f3e8577` を HEAD とする worktreeで実行した。mutation mutant だけは意図的な dirty-worktree measurement であり、baseline/revert/mutant は hash で区別する。evidence/docs-only commit 後の final head は自分自身の log に埋め込めないため、「final HEAD で lane を実行した」とは記録しない。

measurement surface は `crates/synvelis-gateway/src/journal.rs`、`crates/synvelis-gateway/tests/formal_journal/`、`tools/run-formal-kani.mjs`、`mise.toml`、`mise.ci.toml`、`Cargo.toml`、`Cargo.lock` とする。このファイルは evidence/docs-only commit 前に生成されるため、下記 diff は lane execution HEAD と生成時 HEAD の一致確認である。evidence/docs-only commit を含む final HEAD までの measurement surface diff は、final HEAD 確定後に PR 本文へ exact command と出力を記録する。

```text
lane execution HEAD: a1f506ed29d9ba7d0f256360a2ab46af1f3e8577
recorded at HEAD: a1f506ed29d9ba7d0f256360a2ab46af1f3e8577
command: git diff --name-only a1f506ed29d9ba7d0f256360a2ab46af1f3e8577..HEAD -- crates/synvelis-gateway/src/journal.rs crates/synvelis-gateway/tests/formal_journal/ tools/run-formal-kani.mjs mise.toml mise.ci.toml Cargo.toml Cargo.lock
output: empty
```

mutation ledger の production file は baseline/revert で byte-exact に戻す。恒久 diff がないことは `git diff -- crates/synvelis-gateway/src/journal.rs` と SHA256 を PR 本文・mutation ledger で確認する。


## post-merge verification addendum

main へ `bb11ccb3`・`61567b53` が入ったため、evidence commit 後に merge commit `870cf8520a1a18cbc3f65a9a667fb62699176e2f` で取り込んだ。merge は lease 外ファイルを upstream から取り込むだけで、worker がそれらを編集したわけではない。この addendum を書いた時点の HEAD は `0e8a542303c055f33b07ba2e9a8500f2e755d0ff` であり、lane execution HEAD からこの HEAD までの measurement surface diff は空である。この addendum 自体を含む commit の hash は自分自身へ埋め込めないため、最終 final HEAD と完整な commit chain は PR 本文に記録する。

```text
$ git diff --name-only a1f506ed29d9ba7d0f256360a2ab46af1f3e8577..0e8a542303c055f33b07ba2e9a8500f2e755d0ff -- crates/synvelis-gateway/src/journal.rs crates/synvelis-gateway/tests/formal_journal/ tools/run-formal-kani.mjs mise.toml mise.ci.toml Cargo.toml Cargo.lock
empty

commit chain at addendum input HEAD:
bb11ccb3 test(tim04): restore fault-injection oracle の完成 (#922)
61567b53 docs: TIM-04 restore fault oracles の index を追加 (#923)
6ad06514 test(gateway): slice39 proof decomposition evidence を記録する
f64255ec chore(evidence): 生成 Python cache を除外する
870cf852 Merge remote-tracking branch 'origin/main' into feat/659-kgj01-slice39
cc8f7472 test(gateway): slice39 final machine verification を更新する
0e8a5423 docs(evidence): slice39 PR disclosure を修正する
```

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

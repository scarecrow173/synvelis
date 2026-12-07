# slice38 measurement surface / dirty-worktree provenance

## 結論

slice38 の Kani lane と mutation lane は、first commit 前の dirty worktree で実行した。したがって ledger の `target_sha` と mutation ledger の `head` は base commit `7db17c45be0edf8015aaf8fb0a45b99dbc296deb` であり、proof 対象だった `crates/synvelis-gateway/tests/formal_journal/trailing/outcomes.rs` の3行追加は当時 uncommitted diff だった。この `target_sha` は測定対象ファイルが base 内容だったという意味ではなく、base HEAD + uncommitted diff を測ったときの repository HEAD を示す。

測定時の harness 内容は content hash で固定されている。slice38 に関係する43件の formal proof ledger row はすべて `target_sha=7db17c45be0edf8015aaf8fb0a45b99dbc296deb` で、すべて同じ `outcomes_harness_sha256=EB6AE7CAA14B9BF70FADB4D85C8113B1D87C264343C8CAC8FA5BBAD4A4E104C8` を持つ。最終 worktree の `outcomes.rs` SHA256 も同じ `EB6AE7CAA14B9BF70FADB4D85C8113B1D87C264343C8CAC8FA5BBAD4A4E104C8` であり、dirty-worktree 測定時の outcomes harness 内容と最終 HEAD の内容は同一である。

post-merge native lane と prek は merge commit `05d435b2d1b5d5eee2a6ccb47269c25151030f1d` を HEAD とする worktree で実行した。`slice38-main-followup.txt` を追加した後続 commit `78389108e59cc2819045abf49f490313fdb62cee` は evidence/docs-only であり、measurement surface diff はない。final head は自分自身の log に埋め込めないため、「final HEAD で lane を実行した」とは記録しない。

## diff と hash の実測

measurement surface は `crates/synvelis-gateway/src/journal.rs`、`crates/synvelis-gateway/tests/formal_journal/`、`tools/run-formal-kani.mjs`、`mise.toml`、`Cargo.toml`、`Cargo.lock` とする。

```text
slice38 rows: 43
distinct target_sha: 7db17c45be0edf8015aaf8fb0a45b99dbc296deb
distinct outcomes_harness_sha256: EB6AE7CAA14B9BF70FADB4D85C8113B1D87C264343C8CAC8FA5BBAD4A4E104C8
current outcomes.rs SHA256: EB6AE7CAA14B9BF70FADB4D85C8113B1D87C264343C8CAC8FA5BBAD4A4E104C8
current hash matches every slice38 ledger row: true

git diff --name-only 05d435b2d1b5d5eee2a6ccb47269c25151030f1d..78389108e59cc2819045abf49f490313fdb62cee -- <measurement surface>
# output: empty

git diff --name-only 68a6e5d2..HEAD -- <measurement surface>
# output: empty when recorded before the record-only correction commit
```

mutation ledger の `head` も base commit `7db17c45be0edf8015aaf8fb0a45b99dbc296deb` である。mutation 対象の production file は baseline/revert とも SHA256 `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC` で、最終 HEAD に恒久 diff はない。

# Windows 短パスでの検証再現

指定の Orca worktree（`G:/orca/workspaces/synvelis/sv28-pin-4ad7e1e1`）での `mise run verify-full` は exit 1。最初の `cargo fmt --all -- --check` が `ファイル名または拡張子が長すぎます。 (os error 206)` で起動できなかった。これは InfrastructureFailure であり、Rust の fmt 差分や製品テストの Fail ではない。

Coordinator の承認を受けて `git worktree add --detach G:/sv28pin4ad HEAD` を実行し、最新 `origin/main` と等しい `6fe19b057cd3c45dfa1169a4a3b3d38ccb9f4e74` を checkout した。`git diff --binary HEAD -- Cargo.lock crates/synvelis-app/tests/tim03_real_abi_process_oracle.rs` を短パス側へ `git apply -` し、手修正や docs/evidence のコピーは行わなかった。

| 照合 | Orca worktree | 検証専用 `G:/sv28pin4ad` |
| --- | --- | --- |
| `HEAD` | `6fe19b057cd3c45dfa1169a4a3b3d38ccb9f4e74` | 同左（detached） |
| `git status --short` | `M Cargo.lock`、`M crates/synvelis-app/tests/tim03_real_abi_process_oracle.rs`、新規 docs/evidence | 同じ 2 件の `M` のみ |
| 対象差分（`git diff --binary HEAD` を `git hash-object --stdin`） | `3aade61f6650c4f8dbe8a10c6d68a0137c574362`（2 パスを指定） | `3aade61f6650c4f8dbe8a10c6d68a0137c574362`（全差分） |
| `git hash-object Cargo.lock` | `4bdf4797bfddf2c9500de5fefa38c76c64f67796` | 同左 |
| `git hash-object crates/synvelis-app/tests/tim03_real_abi_process_oracle.rs` | `a9493d7d36927d035653d369bb57d3df3d347459` | 同左 |

短パス側で実行した canonical lane は `mise run verify-full` のみ。exit 0 で `fmt-check`、`check-full`、`lint-full`、`test-full` を完走した。実行後にも差分ハッシュ `3aade61f6650c4f8dbe8a10c6d68a0137c574362` と status の 2 件が不変であることを照合した。mbx の出力先を指定・変更していない。実装・コミット・push は Orca worktree に限定する。通常環境での NotRun と短パスでの Pass は [検証結果](sv28-ruviform-pin-4ad7e1e1-validation-summary.md) でも区別した。

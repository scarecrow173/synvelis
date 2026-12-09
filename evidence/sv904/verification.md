# sv904 msrv-verify disk exhaustion の検証記録

- 対象 Issue: `scarecrow173/synvelis#904`
- 関連 tracker: `scarecrow173/synvelis#902`
- 対象ブランチ: `wip/904-msrv`
- base SHA: `ec6aca347475669b50b49dbf35e3b31af9c33a19`
- 検証対象コード SHA: `32c6c07e48ef71927d7cb09682842582dc4fe12e`
- ローカル OS/Arch: Windows 11 x86_64（MINGW64_NT-10.0-26300）
- 記録開始: 2026-12-09 UTC

## 観測された失敗

最新 main CI run 48239904250（SHA `ec6aca347475669b50b49dbf35e3b31af9c33a19`）では、`msrv-verify` job 148084129203 だけが failure だった。runner は Ubuntu 26.04.1 LTS、image は ubuntu-26.04 20261129.15.1 だった。

失敗 step の env には `MISE_ENV: ci` と `CARGO_INCREMENTAL: 0` があった。それでも mise が展開したコマンドは `mise exec rust@1.89.0 -- cargo test --workspace --locked` で、`--profile ci` を持たなかった。最後の link は `target/debug/deps/ctl_01-f95e0654a21d5f14` を出力先として `/usr/bin/x86_64-linux-gnu-ld.bfd: final link failed: No space left on device` で失敗し、`synvelis-project` の test `ctl_01` が compile error になった。

## 原因の切り分け

`test-full` は同じ CI 環境で `cargo test --workspace --locked --profile ci` へ展開される。一方、修正前の `test-msrv` は `MISE_ENV=ci` でも profile 指定のないコマンドへ展開された。この差分が、MSRV lane だけが workspace の CI profile 契約から外れていたことを示す。

MSRV 検証が保証すべき対象は、rust 1.89.0 toolchain で workspace 全体の test を compile・実行できることである。debug info の量はその契約に含まれない。`profile.ci` は workspace crate の debug info を line table だけに制限し、外部依存の debug info を生成しない。したがって、CI で `profile.ci` を使っても MSRV 1.89 の検証意味は弱まらない。

runner の容量不足は発現条件であり、根本原因ではない。最初に壊れていたのは、CI 用に用意された profile と target 分離を MSRV lane が使わなかった点である。cargo は custom profile `ci` の artifact を `target/ci` へ分離する。失敗ログの `target/debug/deps` は、その分離が使われていなかったことを直接示す。

## 失敗の再現証拠

追加した regression test は、base の `mise.toml` を一時的に復元した状態で次の結果になった。

```text
mise run test-ci-summary
tests 42 / pass 41 / fail 1
AssertionError: test-msrv must select the CI profile only in CI
exit_code=1
```

この失敗は CI 上の ENOSPC そのものではない。ローカルで全量 compile を再現するコストが高いため、決定的な CI 失敗ログと、`MISE_ENV=ci` 時のコマンド展開差分を最小再現として使った。

## 実装した修正

`test-msrv` は `mise exec rust@1.89.0 -- cargo test --workspace --locked` を保持したまま、`MISE_ENV=ci` のときだけ `--profile ci` を追加する。同じ条件で `CARGO_INCREMENTAL=0` にする。通常のローカル実行は dev profile のままである。

## ローカル検証 ledger

| command | result | evidence |
| --- | --- | --- |
| `mise run test-ci-summary` | Pass | 42 tests passed / 0 failed |
| `mise run lint-actions` | Pass | actionlint exit 0 |
| `MISE_ENV=ci mise run -n test-msrv` | Pass | `mise exec rust@1.89.0 -- cargo test --workspace --locked --profile ci` へ展開 |
| `mise run -n test-msrv` | Pass | `mise exec rust@1.89.0 -- cargo test --workspace --locked` へ展開 |
| `MISE_ENV=ci mise exec rust@1.89.0 -- rustc --version` | Pass | `rustc 1.89.0 (29483883e 2025-08-04)` |
| `MISE_ENV=ci mise run test-msrv` | 開始確認のみ | compile 開始後に `target/ci` が作られ、既存 `target/debug` と分離された。全量 compile は中断したため Pass ではない |
| `mise run fmt-check` | InfrastructureFailure | `cargo fmt --all -- --check` が semantic checking 前に Windows `os error 206` で終了 |
| package 個別 `cargo fmt -p <pkg> -- --check` | Pass（補助） | 16 package すべて exit 0。canonical `fmt-check` の代替ではない |

`fmt-check` の失敗は本変更に由来しない。変更ファイルは `mise.toml` と `tools/ci-summary.test.mjs` で、Rust source は変更していない。エラーは rustfmt が format 差分を報告する前の Windows path length 制限で、既存記録にある Orca worktree 固有の InfrastructureFailure と同じ症状である。

## branch CI

| run | SHA | purpose | result |
| --- | --- | --- | --- |
| [48251343561](https://github.com/scarecrow173/synvelis/actions/runs/48251343561) | `32c6c07e48ef71927d7cb09682842582dc4fe12e` | exact-head branch workflow dispatch | `msrv-verify` Pass |

`msrv-verify` job 148122225658 では、展開コマンドが `mise exec rust@1.89.0 -- cargo test --workspace --locked --profile ci` だった。test step は 2026-12-09T07:22:11Z に開始し、07:32:17Z に success で終了した。418 件の test result line を集計すると 4,088 passed / 0 failed / 74 ignored だった。job log には `target/ci` 参照が 404 件あり、`target/debug`、`No space left on device`、`final link failed`、`could not compile`、`##[error]` はいずれも 0 件だった。

同じ run の `verify (ubuntu-latest)` job 148122225497 では、canonical の `mise run fmt-check` と `mise run lint-actions` が success だった。ローカル Windows の `fmt-check` は上記の InfrastructureFailure であり、Ubuntu CI の結果を canonical Pass の証拠として使う。

GUI-L2 と EXT-L3 は CI profile の変更に関係しないため NotApplicable である。

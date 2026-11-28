# sv706 test-rt CI profile 検証記録

対象 Issue: `scarecrow173/synvelis#706`  
対象ブランチ: `fix/706-testrt-ci-profile`  
記録日: 2026-11-28 UTC  
OS/Arch: Windows 11 x86_64（MINGW64_NT-10.0-26300）  
Base SHA: `78ff3bab317b2773994bc58edf3753dc462da2fa`（`origin/main`。着手前と最終検証前の `git fetch origin` で確認）  
ローカル検証は変更範囲の検証であり、統合検証は merge 後の対象 SHA に対する必須 CI 結果が証拠である。

## 変更境界

`mise.toml` の `tasks.test-rt` だけを変更した。RT test selection の `rt_` 引数、production code、test file、Cargo profile 定義、`Cargo.lock`、ruviform consumer-verify workflow は変更していない。test を追加・削除・ignore にもしていない。

`tasks.test-rt` は `check-full` / `lint-full` / `test-full` と同じ mise template 契約を使う。`MISE_ENV=ci` のときだけ cargo command に `--profile ci` を挿入し、task env の `CARGO_INCREMENTAL` を `0` にする。local non-CI では `--profile ci` を付けず、外部で設定された `CARGO_INCREMENTAL` を保持し、未設定時だけ `1` を使う。

低水準の linker root cause（rust-lld defect、runner resource pressure、input composition、transient fault）は未確定である。この記録は profile 契約を揃える修正の検証であり、root cause の証明として扱わない。

## 既知の consumer-verify 失敗

ruviform consumer-verify run <https://github.com/scarecrow173/ruviform/actions/runs/46144010070> では、Synvelis lane が `check-full` / `test-full` 通過後の `mise run test-rt` で `target/debug` build を行い、link 段階で失敗した。ログ上の direct failure は test assertion ではなく `collect2: fatal error: ld terminated with signal 7 [Bus error]` で、`synvelis-player` の test binary `ctl_02`、`pc_c6_oracle_pl_rt`、`tim03_loop_boundary`、`sf04_probe_adapter` の compile/link が `error: could not compile` に達した。この観測は修正前 run の記録であり、修正後の verdict ではない。

## mise contract の確認

canonical command の dry-run 結果は次のとおりである。

| command | observed command | exit |
| --- | --- | --- |
| `mise run --dry-run test-rt` | `cargo test --workspace --locked rt_` | 0 |
| `MISE_ENV=ci mise run --dry-run test-rt` | `cargo test --workspace --locked --profile ci rt_` | 0 |

CI 実走 log の先頭も `[test-rt] $ cargo test --workspace --locked --profile ci rt_` であった。`CARGO_INCREMENTAL=0` の適用は、`test-full` と同じ task env template を `tasks.test-rt` に設定した静的契約で確認した。`target/ci/incremental` には実行後も incremental compilation unit が 0 件だったが、これは profile/env 双方に一致する補助観測であり、env 適用の単独証明ではない。

## ローカル検証

| command | result | evidence |
| --- | --- | --- |
| `mise run fmt-check` | Fail（exit 1） | Windows 環境で workspace-wide rustfmt 起動が `ファイル名または拡張子が長すぎます。 (os error 206)` で失敗。コード違反とは切り分ける。 |
| `cargo fmt --package synvelis-player --package synvelis-project --package synvelis-recording -- --check` | Pass（exit 0） | 補助証拠（canonical = mise）。変更に Rust file は含まれない。 |
| `mise run test-rt` | Pass（exit 0） | 2026-11-28T15:54:17Z–16:04:23Z。342 個の test binary を実行し、cargo filter `rt_` に一致した 173 件が pass、0 件 fail、既存の ignored は 6 件。 |
| `MISE_ENV=ci mise run test-rt` | Pass（exit 0） | 2026-11-28T16:05:39Z–16:10:46Z。先頭 command は `cargo test --workspace --locked --profile ci rt_`。342 個の test binary を実行し、173 件 pass、0 件 fail、既存の ignored は 6 件。CI toolchain は rustc/cargo 1.99.0。 |
| `mise exec -- prek run --all-files` | Pass（exit 0） | evidence 追記後の全 file に対する hook。check-toml を含む。 |

## 受入条件の状態

| 受入条件 | 状態 | 根拠 |
| --- | --- | --- |
| `MISE_ENV=ci` の `mise run test-rt` が `--profile ci` で実行され、CI 時 `CARGO_INCREMENTAL=0` が適用される。local non-CI 既定挙動は変えない。 | Pass | dry-run と CI 実走の exact command、canonical `*-full` と同じ task env template。 |
| RT test selection と RT contract を弱めず、test を ignore/skip/delete しない。 | Pass | diff は `mise.toml` の task 契約と evidence のみ。`rt_` 引数は保持し、test file を変更していない。 |
| 修正後 SHA を使った ruviform consumer-verify で Synvelis lane が `test-rt` へ到達し、結果を判別できる。 | NotRun | consumer-verify dispatch 前。 |
| Synvelis branch CI で `rt-verify` と decisive lane が pass する。 | NotRun | branch CI dispatch 前。 |
| ruviform#1066 tracker update に使える evidence を PR 本文に記録する。 | NotRun | consumer-verify run 未取得。 |

## 記録上の注意

タスク前提にあった `.devin/dispatch-specs/rf1066-consumer-verify-linker.explore.json` はこの worktree に存在しなかった。Issue #706 本文に転記された探索結果と、ruviform run 46144010070 の実ログを canonical source として使った。

docs index（`docs/**/README.md`）は編集していない。Coordinator が統合時に整備する。

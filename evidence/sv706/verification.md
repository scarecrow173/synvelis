# sv706 test-rt CI profile 検証記録

対象 Issue: `scarecrow173/synvelis#706`  
対象ブランチ: `fix/706-testrt-ci-profile`  
記録日: 2026-11-28 UTC  
OS/Arch: Windows 11 x86_64（MINGW64_NT-10.0-26300）  
Base SHA: `78ff3bab317b2773994bc58edf3753dc462da2fa`（`origin/main`。着手前と最終検証前の `git fetch origin` で確認）  
最終 branch SHA: `5e1a94f2881b07266eee96f3a57b7ce2e70bcd3d`
ローカル検証は変更範囲の検証であり、統合検証は merge 後の対象 SHA に対する必須 CI 結果が証拠である。

## 変更境界

変更は次の 2 点と evidence に限定した。

1. `mise.toml` の `tasks.test-rt` を `check-full` / `lint-full` / `test-full` と同じ mise template 契約へ揃え、`MISE_ENV=ci` のときだけ cargo command に `--profile ci` を挿入し、task env の `CARGO_INCREMENTAL` を `0` にする。local non-CI では `--profile ci` を付けず、外部で設定された `CARGO_INCREMENTAL` を保持し、未設定時だけ `1` を使う。
2. `.github/workflows/ci.yml` の `rt_` non-empty guard だけを、Coordinator の lease 拡張許可に基づき同じ CI profile 契約へ揃えた。`MISE_ENV=ci` では guard の list/build にも `--profile ci` を渡し、job env 由来の `CARGO_INCREMENTAL=0` をそのまま使う。non-CI では profile 引数を空配列のままにする。他 job・他 workflow・workflow 構造は変更していない。

RT test selection の `rt_` 引数、production code、test file、Cargo profile 定義、`Cargo.lock`、ruviform consumer-verify workflow は変更していない。test を追加・削除・ignore にもしていない。

低水準の linker root cause（rust-lld defect、runner resource pressure、input composition、transient fault）は未確定である。この記録は profile 契約を揃える修正の検証であり、root cause の証明として扱わない。特に、後述する branch CI の disk exhaustion は初回 branch lane 失敗の環境 evidence であり、ruviform 原初 failure の root cause を証明するものではない。

## 既知の consumer-verify 失敗

ruviform consumer-verify run <https://github.com/scarecrow173/ruviform/actions/runs/46144010070> では、Synvelis lane が `check-full` / `test-full` 通過後の `mise run test-rt` で `target/debug` build を行い、link 段階で失敗した。ログ上の direct failure は test assertion ではなく `collect2: fatal error: ld terminated with signal 7 [Bus error]` で、`synvelis-player` の test binary `ctl_02`、`pc_c6_oracle_pl_rt`、`tim03_loop_boundary`、`sf04_probe_adapter` の compile/link が `error: could not compile` に達した。この観測は修正前 run の記録であり、修正後の verdict ではない。

## mise contract の確認

canonical command の dry-run 結果は次のとおりである。

| command | observed command | exit |
| --- | --- | --- |
| `mise run --dry-run test-rt` | `cargo test --workspace --locked rt_` | 0 |
| `MISE_ENV=ci mise run --dry-run test-rt` | `cargo test --workspace --locked --profile ci rt_` | 0 |

CI 実走 log の先頭も `[test-rt] $ cargo test --workspace --locked --profile ci rt_` であった。`CARGO_INCREMENTAL=0` の適用は、`test-full` と同じ task env template を `tasks.test-rt` に設定した静的契約と、branch CI job log の env 表示で確認した。`target/ci/incremental` にはローカル実行後も incremental compilation unit が 0 件だったが、これは profile/env 双方に一致する補助観測であり、env 適用の単独証明ではない。

workflow guard は `MISE_ENV=ci` で `--profile` / `ci` の 2 引数、non-CI で 0 引数になる shell expansion であることをローカルで確認した。guard 自身の end-to-end 挙動は branch CI log を canonical evidence とする。

## ローカル検証

| command | result | evidence |
| --- | --- | --- |
| `mise run fmt-check` | Fail（exit 1） | Windows 環境で workspace-wide rustfmt 起動が `ファイル名または拡張子が長すぎます。 (os error 206)` で失敗。コード違反とは切り分ける。 |
| `cargo fmt --package synvelis-player --package synvelis-project --package synvelis-recording -- --check` | Pass（exit 0） | 補助証拠（canonical = mise）。変更に Rust file は含まれない。 |
| `mise run test-rt` | Pass（exit 0） | 2026-11-28T15:54:17Z–16:04:23Z。342 個の test binary を実行し、cargo filter `rt_` に一致した 173 件が pass、0 件 fail、既存の ignored は 6 件。厳密 `rt_` prefix test は 13 件 pass / 0 ignored。 |
| `MISE_ENV=ci mise run test-rt` | Pass（exit 0） | 2026-11-28T16:05:39Z–16:10:46Z。先頭 command は `cargo test --workspace --locked --profile ci rt_`。342 個の test binary を実行し、173 件 pass、0 件 fail、既存の ignored は 6 件。CI toolchain は rustc/cargo 1.99.0。 |
| `mise run lint-actions` | Pass（exit 0） | `.github/workflows/ci.yml` の guard 修正後に actionlint を実行。 |
| `mise exec -- prek run --all-files` | Pass（exit 0） | evidence 追記後の全 file に対する hook。check-toml と actionlint を含む。guard 修正後にも再実行して Pass。 |

## 初回 branch CI の失敗分類

初回 branch CI run <https://github.com/scarecrow173/synvelis/actions/runs/46164170146>（SHA `7729771c83e330fad5590002a5c0fade44c88870`）では、`test-rt` は正しく `cargo test --workspace --locked --profile ci rt_` を実行したが `rt-verify` が失敗した。失敗は test assertion ではなく build/link 段階だった。

重要な観測は次のとおりである。

- `rt_` non-empty guard が先に dev/test profile で 342 binary を `target/debug` へ build し、`Finished \`test\` profile ... in 7m 40s` だった。
- 続く `mise run test-rt` は別 profile の `target/ci` build を開始した。
- exact failing command は `cc ... -fuse-ld=lld ... -o target/ci/deps/x_e2e-0ed733d0c4300d37` と `cc ... -fuse-ld=lld ... -o target/ci/deps/rcp07_gate-cd83c28315573b41` で、crate/test binary は `synvelis-render` の `x_e2e` と `rcp07_gate`。
- 両方とも `collect2: fatal error: ld terminated with signal 7 [Bus error], core dumped` で `error: could not compile` となった。
- 同じ build 内で `ruviform-script-luau` の cc-rs compile が `/tmp/cc*.s` への `No space left on device` を 8 件報告した。
- したがって初回 branch lane では runner disk exhaustion が存在した。Bus error との因果は独立には証明していないが、dev profile guard と ci profile test の二重 build が resource pressure を増やしていたことは log 上の事実である。

この evidence は Pass と扱わない。guard 側も同じ CI profile で list/build する最小修正を追加し、初回失敗の再現条件（`target/debug` と `target/ci` の二重 build）を除去した。

## 修正後 branch CI / rt-verify

修正後 branch CI run <https://github.com/scarecrow173/synvelis/actions/runs/46167849576>（SHA `5e1a94f2881b07266eee96f3a57b7ce2e70bcd3d`）の `rt-verify` は pass した。

- guard: 2026-11-28T16:57:24Z–17:01:08Z、success。strict `rt_` contract test count は 13。
- `mise run test-rt`: 2026-11-28T17:01:08Z–17:01:14Z、success。exact command は `cargo test --workspace --locked --profile ci rt_`。
- guard の build/run path は `target/ci` で、`target/debug` は log に出なかった。guard は `Finished \`ci\` profile ... in 3m 36s`、test-rt は `Finished \`ci\` profile ... in 0.72s` で、guard が作った CI profile artifact を再利用した。
- test 集計: 342 binaries、173 passed / 0 failed / 6 existing ignored / 3509 filtered out。
- `error: linking`、`Bus error`、`No space left on device` は 0 件。
- job env に `CARGO_INCREMENTAL: 0` が記録された。

Full branch CI run 46167849576 は completed / success だった。`rt-verify` に加え、`verify (ubuntu-latest)`、`verify (windows-latest)`、`verify-macos`、`msrv-verify`、`dep-guard`、全 `gw10-verify`、全 `ui-verify`、`evidence`、`ci-summary` が success だった。foreground `gh run watch 46167849576 --exit-status` は最終的に exit 0 を返した。watch 途中の GitHub API 500/502 は run result ではない。

## ruviform consumer-verify（修正後 SHA）

最終 SHA `5e1a94f2881b07266eee96f3a57b7ce2e70bcd3d` に対する ruviform consumer-verify run <https://github.com/scarecrow173/ruviform/actions/runs/46167884828> は completed / success で、Synvelis lane `verify-synvelis` も success だった。ruviform candidate SHA は `e3f650167712da00d2849a09479c2a950a127f8f`、consumer requested/resolved/expected SHA はすべて `5e1a94f2881b07266eee96f3a57b7ce2e70bcd3d` で `shaMatch=true` だった。foreground `gh run watch 46167884828 --exit-status` は exit 0 を返した。

- `test-rt lane (RT no-alloc)`: success。exact command は `cargo test --workspace --locked --profile ci rt_`。
- test 集計: 342 binaries、173 passed / 0 failed / 6 existing ignored / 3509 filtered out。
- `error: linking`、`Bus error`、`No space left on device` は 0 件。
- artifact `consumer-evidence-synvelis-attempt-1`（artifact id `15271819822`）の `consumer-evidence-synvelis.json` は status `pass`、coverage `pass=18, fail=0, notRun=1, unsupported=3, skipped=1`、`synvelis-test-rt` lane outcome `pass` を記録した。
- なお先行 run <https://github.com/scarecrow173/ruviform/actions/runs/46164189454>（SHA `7729771c83e330fad5590002a5c0fade44c88870`）でも同じく Synvelis lane success / test-rt pass を確認済みである。最終 SHA に対する evidence は 46167884828 を正本とする。

## 受入条件の状態

| 受入条件 | 状態 | 根拠 |
| --- | --- | --- |
| `MISE_ENV=ci` の `mise run test-rt` が `--profile ci` で実行され、CI 時 `CARGO_INCREMENTAL=0` が適用される。local non-CI 既定挙動は変えない。 | Pass | dry-run、branch CI exact command、consumer exact command、canonical `*-full` と同じ task env template。 |
| RT test selection と RT contract を弱めず、test を ignore/skip/delete しない。 | Pass | `rt_` 引数は保持。strict `rt_` count 13 を guard が確認し、test file は未変更。既存 ignored 6 件の意味を変えていない。 |
| 修正後 SHA を使った ruviform consumer-verify で Synvelis lane が `test-rt` へ到達し、結果を判別できる。 | Pass | run 46167884828 の `verify-synvelis` success、`synvelis-test-rt` pass、artifact status pass。linker bus error は再発しなかった。 |
| Synvelis branch CI で `rt-verify` と decisive lane が pass する。 | Pass | run 46167849576 completed/success。`rt-verify`、3 OS `verify`、`msrv-verify`、`evidence`、`ci-summary` を含む全 job success。 |
| ruviform#1066 tracker update に使える evidence を PR 本文に記録する。 | Pass | 修正後 consumer run 46167884828 completed/success、SHA tuple、artifact id `15271819822`、test-rt 集計を PR 本文へ転記した。 |

## 記録上の注意

タスク前提にあった `.devin/dispatch-specs/rf1066-consumer-verify-linker.explore.json` はこの worktree に存在しなかった。Issue #706 本文に転記された探索結果と、ruviform run 46144010070 / Synvelis branch run 46164170146 / 46167849576 / consumer run 46167884828 の実ログを canonical source として使った。

`scarecrow173/ruviform#1066` は外部 repository の Issue なので、本文と PR では GitHub auto-reference を避けるため inline code 表記にする。

docs index（`docs/**/README.md`）は編集していない。Coordinator が統合時に整備する。

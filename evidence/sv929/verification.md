# sv929 fmt-check os error 206 の検証記録

- 対象 Issue: `scarecrow173/synvelis#929`
- 対象ブランチ: `scarecrow173/sv929-fmt-oserror206`
- base SHA: `fca1d60c2793c99255b8db7966029e840461d8e8`
- 実装 SHA: `59f00c3cb489dd1d45a9312a5f54587bc53e090b`
- ローカル OS/Arch: Windows 11 x86_64（10.0.26300.10248、MINGW64_NT-10.0-26300）
- toolchain: rustc 1.99.1、cargo 1.99.1、rustfmt 1.10.0-stable、node v26.12.1
- 記録日: 2026-12-09 UTC

## 原因の切り分け

失敗していた層は rustfmt によるファイル検査ではなく、cargo-fmt が rustfmt 子プロセスを起動する地点だった。base SHA で `cargo fmt --all -v -- --check` を実行すると、410 個の target root を 1 つの rustfmt コマンドラインへ連結していた。測定したコマンドラインは 41,431 文字で、Windows `CreateProcess` の 32,767 UTF-16 文字制限を超えていた。最初のエラーは `ファイル名または拡張子が長すぎます。 (os error 206)` であり、format 差分はまだ検査されていなかった。

worktree path 自体は 48 文字で、単独ファイルの `MAX_PATH` 超過が支配因ではない。同じ workspace root prefix が 410 個の絶対パスへ繰り返し入るため、合計コマンドライン長が制限を超える。実際、package 単位では `synvelis-app` が 9,786 文字、`synvelis-project` が 7,485 文字、`synvelis-player` が 6,416 文字で、個別には制限を下回っていた。short-path mirror で Pass した過去観測と矛盾しない。

この failure mode は upstream の `rust-lang/rustfmt` issue `6934` と同じである。upstream は PR `7249` で `@path` response file による回避を取り込んだが、ローカルの rustfmt 1.10.0-stable にはその対応がない。したがって、このリポジトリでは toolchain 更新を待たずに canonical lane 側で bounded batching を行う。

## 実装した修正

`mise run fmt` と `mise run fmt-check` は `tools/cargo-fmt-batched.mjs` を呼ぶ。script は `cargo metadata --format-version 1 --no-deps` から target root を集め、cargo-fmt と同じく local path dependency を再帰的に辿る。canonicalize した path で重複を除き、edition ごとに分け、file 引数の合計が 24,000 文字を超えない batch に分けて rustfmt を順に実行する。batch のいずれかが失敗しても残りを実行し、最初の非 zero exit code を返す。

rustfmt の rule、edition、対象範囲は変更していない。`target-identity.json` の照合では、cargo-fmt が列挙した 410 個の target root と wrapper が列挙した 410 個が一致し、不足 0、余分 0 だった。現在の worktreeでは edition 2024 だけが対象で、248 root と 162 root の 2 batch になった。file 引数長はそれぞれ 23,961 文字と 15,800 文字だった。

## 検証 ledger

| command | result | evidence |
| --- | --- | --- |
| `cargo fmt --all -v -- --check` | exit 1、os error 206、command line 41,431 chars | `lane-logs/cargo-fmt-diagnostics.log.txt` |
| target identity 照合 | cargo-fmt 410、wrapper 410、missing 0、extra 0 | `target-identity.json` |
| `mise run fmt-check` | Pass、exit 0、410 target roots、2 batches | `lane-logs/fmt-check-clean.log.txt` |
| 意図的 violation 後の `mise run fmt-check` | Pass、exit 1、`crates/synvelis-cli/src/main.rs:172` の diff を検出 | `lane-logs/fmt-check-violation.log.txt`、`lane-logs/intentional-violation.diff` |
| violation 復元後の `git diff --exit-code -- crates/synvelis-cli/src/main.rs` | Pass、exit 0 | `runs.jsonl` |
| `mise run fmt` | Pass、exit 0、実行後の `crates/` diff なし | `lane-logs/fmt-write.log.txt` |
| `mise run test-fmt-batched` | Pass、3 passed / 0 failed | `lane-logs/test-fmt-batched.log.txt` |
| `node --check` × 2、`prek run check-toml --files mise.toml`、mise dry-run × 3 | Pass | `lane-logs/syntax-and-task-expansion.log.txt` |
| Linux Docker smoke | Pass、exit 0、410 target roots、1 batch | `lane-logs/linux-docker-smoke.log.txt` |

negative control では、`fn exit_code` の空白だけを崩した一時差分を入れた。`fmt-check` は rustfmt diff を出して exit 1 になり、infrastructure failure と product の format violation を区別できることを確認した。確認後は元の bytes へ戻し、対象ファイルの diff が空であることを確認した。

Linux smoke は Docker image `rust:1.99-bookworm` に Node.js 18.20.4 と rustfmt component を入れた一時 container で実行した。Linux では `/src` 配下の短い path になり、410 target root が 1 batch だった。macOS 環境は利用できないため NotRun とする。GUI-L2 と EXT-L3 は fmt 検証 wrapper の変更に関係しないため NotApplicable とする。


## merged follow-up hardening: target ordering と identity evidence

- 対象ブランチ: `scarecrow173/sv929-fmt-order-hardening`
- 実装 SHA: `040bf57a4b112118659c24cef657d8624b10449a`
- ローカル OS/Arch: Windows 11 x86_64（10.0.26300.10248、MINGW64_NT-10.0-26300）
- toolchain: rustc 1.99.1、cargo 1.99.1、rustfmt 1.10.0-stable、node v26.12.1

follow-up では、installed cargo-fmt の verbose output と upstream `src/cargo-fmt/main.rs` の semantics を oracle にした。cargo-fmt は local path dependency を再帰的に辿りながら target を canonical path 順の `BTreeSet` へ入れる。同じ canonical path が複数回現れても `BTreeSet` は最初に挿入された target を保持し、後続 target の edition や kind で置き換えない。その後 `BTreeMap` で edition ごとに分けるため、edition 自体は順序付きで、各 edition 内の file 順は canonical target sequence を stable に filtering した順になる。

wrapper はこの semantics に合わせ、target `{ path, edition, kind }` を保持し、Windows の verbatim canonical path を含む component-aware ordering で並べる。重複 target の kept/skipped edition/kind を inventory へ記録し、rustfmt への引数順も cargo-fmt と同じく files、`--edition`、rustfmt args とした。batching 上限 24,000 file-arg chars は変更していない。

`tools/cargo-fmt-target-identity.mjs` は `cargo fmt --all -v -- --check` の target lines を parse し、wrapper inventory と照合する。Windows では direct cargo-fmt が os error 206 で exit 1 になるが、target lines は spawn 前に emit されるため oracle として使える。`cargoFmtExitCode: 1` はこの infrastructure failure を示し、target identity 検査の失敗ではない。hardening 後の `target-identity.json` は count/multiset だけでなく、missing 0、extra 0、path sequence match、target sequence match、edition sequence match、per-target edition parity、kind parity、within-edition order match を記録する。現在の workspace では metadata duplicate target collapse は 0 だった。重複時の first-insert tie-break は mixed-edition unit fixture で固定した。

### follow-up hardening ledger

| command | result | evidence |
| --- | --- | --- |
| `node tools/cargo-fmt-target-identity.mjs evidence/sv929/target-identity.json` | Pass、exit 0、cargo 410、wrapper 410、missing 0、extra 0、target sequence / edition parity / within-edition order すべて match | `target-identity.json`、`lane-logs/target-identity-hardening.log.txt` |
| `mise run fmt-check` | Pass、exit 0、410 target roots、2 batches | `lane-logs/fmt-check-hardening-clean.log.txt` |
| 意図的 violation 後の `mise run fmt-check` | Pass、exit 1、`crates/synvelis-cli/src/main.rs:173` の rustfmt diff を検出 | `lane-logs/fmt-check-hardening-violation.log.txt`、`lane-logs/intentional-violation-hardening.diff` |
| violation 復元後の `git diff --exit-code -- crates/synvelis-cli/src/main.rs` | Pass、exit 0 | `runs.jsonl` |
| `mise run fmt` | Pass、exit 0、実行後の `crates/` diff なし | `lane-logs/fmt-write-hardening.log.txt` |
| `mise run test-fmt-batched` | Pass、7 passed / 0 failed。mixed-edition fixture で canonical ordering、edition stable partition、batching、duplicate tie-breakを固定 | `lane-logs/test-fmt-batched-hardening.log.txt` |
| `node --check` × 3、`prek run --files ...`、`prek run check-toml --files mise.toml`、mise dry-run × 3 | Pass | `lane-logs/syntax-and-task-expansion-hardening.log.txt` |
| Linux Docker smoke | Pass、exit 0、Node.js 18.20.4、unit tests 7 passed / 0 failed、410 target roots、1 batch | `lane-logs/linux-docker-smoke-hardening.log.txt` |

最初の Linux smoke 試行は Git Bash の path conversion で Docker working directory `/src` が `C:/Program Files/Git/src` に変換され、exit 125 の環境エラーだった。`MSYS_NO_PATHCONV=1` で再実行した lane を採用し、失敗試行を product defect として扱っていない。macOS は利用できないため NotRun、GUI-L2 / EXT-L3 はこの変更でも NotApplicable とする。

## 残る制限

direct な `cargo fmt --all -- --check` は、installed cargo-fmt が upstream fix を持たない間は引き続き失敗しうる。canonical lane は `mise run fmt-check` であり、この Issue の修正は direct command を直すものではない。過去の evidence に記録された InfrastructureFailure と mirror workaround の verdict は書き換えていない。

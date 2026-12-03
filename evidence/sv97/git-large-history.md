# synvelis#97 B-02 — large-history bounded-resource evidence (local real git lane)

Date: 2026-12-04。対象は closeout evaluation の blocking row B-02 に対応する
large-history/resource/performance-envelope slice である。Issue #97 の close
判定、他 blocking row の解消、GUI/RT/remote/provider/consumer acceptance の
証明ではない。

## ID mapping の正直な境界

固定 matrix ledger の `VCS-GIT-06` row は `cancel/secret/budget` を指す。
一方 closeout evaluation B-02 は同じ番号を large-history envelope の文脈で使う。
この不一致を解消済みとは扱わず、本書は **B-02 large-history local lane** として
記録する。`VCS-GIT-06` 固定 row を上書きする統合 ledger 更新や canonical row の
再定義は Coordinator 側の統合作業に残す。

## Environment

| Field | Value |
| --- | --- |
| Synvelis commit | `4d0933e7` (merged origin/main) + this branch change set |
| Cargo.lock Ruviform SHA | `29ee79587b4c80327e7a6532722a7a519a976c52` |
| OS/FS | Windows, NTFS (local temp fixture) |
| Git | `git version 2.54.0.windows.1` |
| Rust | `rustc 1.99.1 (58cf8f9c3 2026-10-13)` |
| Plugin | not applicable — headless VCS provider fixture |
| Fixture | real local git object store; deterministic linear 8192 commits; scoped project path `proj`; page cap 100 |
| CI/PR URL | https://github.com/scarecrow173/synvelis/pull/817 ; canonical integration CI is post-merge Coordinator evidence |

## Acceptance ledger row

| Case | Expected | Observed | Status | Recovery/Rollback |
| --- | --- | --- | --- | --- |
| B-02 large-history bounded-resource local lane | page cap 100 を保ち、first/middle page が baseline-derived wall envelope 内、parent RSS delta が 64 MiB 以下、cancel が partial state を残さず、oracle で index/worktree/HEAD/ref が不変 | 5 回の page test が全て Pass。raw first baseline 77〜82 ms、raw middle baseline 65〜103 ms、provider first 181〜265 ms、provider middle 178〜230 ms。parent peak RSS は約 10.8〜10.9 MiB、delta は全計測で 0 bytes。cancel test Pass、cancel observation 42 ms。read-only oracle と index-lock absence は両 test で一致 | **Pass\***（headless local real-git lane only） | failure は test failure として顕在化。provider は read-only inquiry で rollback 不要 |

`Pass*` は固定 matrix row の product close ではなく、この fixture lane の実測合格だけを意味する。

## Measurements

### Before provider batching（補助観測）

初期実装のまま測定した 1 回の補助値では、raw `rev-list` 92 ms に対し provider
first page 10110 ms、middle page 8997 ms。page cap は守られていたが、metadata
取得が commit/parent ごとの process spawn に比例し、baseline 比で明確に悪かった。
このため性能閾値を緩めるのではなく provider を最小限修正した。

### After provider batching（5 repeats）

| Run | raw first ms | raw middle ms | provider first ms | provider middle ms | RSS delta first/mid bytes | Result |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| 1 | 77 | 65 | 265 | 206 | 0/0 | Pass |
| 2 | 80 | 66 | 208 | 230 | 0/0 | Pass |
| 3 | 80 | 66 | 182 | 208 | 0/0 | Pass |
| 4 | 82 | 103 | 181 | 178 | 0/0 | Pass |
| 5 | 78 | 93 | 184 | 180 | 0/0 | Pass |

Wall envelope は `max(1000 ms, scoped rev-list baseline × 20)`。倍率 20 と
1 秒 floor は regression tripwire であり、agreed product performance baseline
ではない。RSS tripwire 64 MiB は parent test process の peak working set delta
に対する保守的な envelope であり、これも product baseline ではない。

Cancellation lane は `vcs06_large_history_cancel_wall_ms=42`、typed
`VcsError::Cancelled`、no partial page/cursor、fresh request が cap 100 を返す
ことを観測した。

## Measurement limitations

- RSS は test parent process peak working set。短命な child git process が使った
  peak memory は含まれず、独立 envelope は **NotRun / unsupported measurement**。
- Windows では `Get-Process.PeakWorkingSet64` を使う。 fixture や git child が
  page 中に終了するため、子プロセス合計の厳密な peak ではない。
- raw baseline は同じ fixture・同じ scope の `git rev-list` のみ。provider は
  HEAD resolution、rev-list、metadata batch、parent batch、object parse を行うため、
  baseline と同じ処理ではなく回帰比較用の lower bound。
- cancellation timing matrix は公開 seam での観測であり、git child の各 pipe 状態へ
  injection する専用 fault matrix ではない。

## Verification record

Canonical は mise。直接 cargo の repeat measurement は補助証拠。

| Command | Exit | Result |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | **Fail（environment/tool invocation）**: workspace-wide `cargo fmt --all -- --check` が Windows `os error 206`（file name or extension too long）で起動失敗。Rust source の format diff 検査まで到達していない |
| `cargo fmt -p synvelis-library -- --check`（補助） | 0 | Pass |
| `cargo fmt -p synvelis-project -- --check`（補助） | 0 | Pass |
| `mise run check synvelis-library` | 0 | Pass（main merge 後も再実施） |
| `mise run lint synvelis-library` | 0 | Pass（main merge 後も再実施） |
| `mise run test synvelis-library` | 0 | Pass（main merge 前の全 package test。`vcs03_git_provider` 20/20、`vcs06_git_matrix` 9/9 を含む） |
| `mise run test synvelis-library --test vcs06_git_matrix` | 0 | Pass（main merge 後の最終対象 test。9/9） |
| `mise run check synvelis-project` | 0 | Pass（main merge 後も再実施） |
| `mise run lint synvelis-project` | 0 | Pass（main merge 後も再実施） |
| `mise run test synvelis-project` | 0 | Pass（main merge 後も再実施） |
| `mise run test-rt` | NotRun | 変更は read-only VCS history inquiry で RT audio callback を触らないため本 slice では未実施 |
| 補助: `cargo test --locked -p synvelis-library --test vcs06_git_matrix large_history_pages_stay_bounded -- --nocapture` ×5 | 0 | Pass。上記 5 repeats |
| 補助: `cargo test --locked -p synvelis-library --test vcs06_git_matrix large_history_cancellation -- --nocapture` | 0 | Pass。cancel 42 ms |

## Read-only oracle

fixture 側で index bytes hash、porcelain status、HEAD commit/ref、staged entries
を比較した。fixture の `git status` が最初の一度だけ index stat data を refresh
し得るため warm-up 後の stable oracle を baseline にしている。Provider 呼出後も
oracle は一致し、`.git/index.lock` は残らなかった。

## Remaining NotRun lanes

- real network remote / authentication / credential helper matrix
- GUI / IME / accessibility / consumer diff view
- RT audio callback noninterference and no-allocation proof
- OS crash durability, power loss, cross-device rename semantics
- real plugin host and end-to-end consumer precision/performance
- child git process memory envelope
- canonical fixed-matrix row-ID reconciliation and ledger integration

## Rollback

本変更は provider read path、test fixture、docs/evidence のみであり、writer・sync・
render_policy apply・RT callback・GUI を変更しない。 rollback は branch revert で
十分であり、fixture 側には persistent state mutation を残さない。

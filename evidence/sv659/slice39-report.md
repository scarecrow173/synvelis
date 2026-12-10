# slice39 report — K-GJ-01 gateway replay proof decomposition

生成時刻: 2026-12-07T08:59:39.043388Z

## 対象と保証範囲

slice39 では、fixed-length short-tail の3 parent `trailing::p14::t00`（n=34, high cost risk）、`trailing::p03::t08`（n=31, medium cost risk）、`trailing::p06::t14`（n=40, medium cost risk）を、既存 `short_tail_outcomes!` macro invocation の追加だけで first outcome shard へ coverage-preserving に分解した。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。solver attribute、solver 導入、runner solver 入口変更はない。

K-GJ-01 全域、44 byte 超、cap 近傍、allocation failure、file/FS/recovery、Authorization/Recovery、製品全体保証、全域 Sync Commit はこの slice の保証範囲外である。今回の保証は固定長入力の short-tail outcome shard と selective regression に限る。

## verdict 要約

- 新規9 child: 9 Pass / 0 Fail / 0 NotRun-or-Missing。
- coverage accounting: 523 rows・210 Pass / 313 Required-or-NotRun / 0 Fail（全件 Pass 時の期待は523 rows・210 Pass / 313 Required-or-NotRun / 0 Fail）。
- mutation: killed（native detected=yes, Kani detected=yes, byte_equal=yes, post native exit=0, post Kani=passed）。
- production `journal.rs` 恒久 diff: なし。mutation 用の一時 diff だけを使い、byte-exact revert を確認対象とする。
- regression missing: 0、regression non-Pass: 0。
- lane ledger と raw log/exit artifact の機械一致 mismatch: 0。

## coverage accounting

baseline は slice38 coverage audit の 517 rows・201 Pass / 316 Required-or-NotRun / 0 Fail を直接使う。slice37 の historical artifact correction は slice38 で解消済みなので、slice39 では新たな correction を引き継がない。

親3行を外し子9行を加える。actual verdict に従う merged coverage は 523 rows・210 Pass / 313 Required-or-NotRun / 0 Fail で、short-tail Required/NotRun は 230 件である。親/子/diagnostic run、solo rerun、control、solver probe、mutation run は coverage に二重計上しない。

## Kani lane

| lane | receipt | verdict | exit | matched | Verification Time | shell wall | cause |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| new p14_t00 first_bad_checksum | `slice39-p14-t00-first-bad-checksum` | Pass | 0 | 1 | 35.456646s | 114.331262s | - |
| new p14_t00 first_sequence_gap | `slice39-p14-t00-first-sequence-gap` | Pass | 0 | 1 | 36.992172s | 86.18713s | - |
| new p14_t00 first_accepted | `slice39-p14-t00-first-accepted` | Pass | 0 | 1 | 80.47528s | 133.975203s | - |
| new p03_t08 first_bad_checksum | `slice39-p03-t08-first-bad-checksum` | Pass | 0 | 1 | 24.701015s | 73.462865s | - |
| new p03_t08 first_sequence_gap | `slice39-p03-t08-first-sequence-gap` | Pass | 0 | 1 | 26.253183s | 76.720427s | - |
| new p03_t08 first_accepted | `slice39-p03-t08-first-accepted` | Pass | 0 | 1 | 55.587624s | 107.824918s | - |
| new p06_t14 first_bad_checksum | `slice39-p06-t14-first-bad-checksum` | Pass | 0 | 1 | 27.93588s | 78.520679s | - |
| new p06_t14 first_sequence_gap | `slice39-p06-t14-first-sequence-gap` | Pass | 0 | 1 | 29.239471s | 78.309962s | - |
| new p06_t14 first_accepted | `slice39-p06-t14-first-accepted` | Pass | 0 | 1 | 70.85872s | 130.343961s | - |
| len00 single regression | `slice39-exact-len00-single` | Pass | 0 | 1 | 0.424621s | 47.359279s | - |
| len01 single regression | `slice39-exact-len01-single` | Pass | 0 | 1 | 0.7072s | 50.49899s | - |
| bad header regression | `slice39-bad-header` | Pass | 0 | 1 | 15.465717s | 67.971187s | - |
| incomplete first regression | `slice39-incomplete-first` | Pass | 0 | 1 | 10.963491s | 61.27987s | - |
| K-GJ-02 regression | `slice39-kgj02` | Pass | 0 | 1 | 34.707886s | 82.941832s | - |
| K-GJ-03 regression | `slice39-kgj03` | Pass | 0 | 1 | 24.146334s | 72.231361s | - |
| class outcome regression | `slice39-class-p00-bad-checksum` | Pass | 0 | 1 | 26.680307s | 74.978506s | - |
| p11 accepted representative | `slice39-regression-p11-t00-first-accepted` | Pass | 0 | 1 | 77.90583s | 130.339653s | - |
| p05 accepted representative | `slice39-regression-p05-t08-first-accepted` | Pass | 0 | 1 | 63.438763s | 115.026657s | - |
| p08 accepted representative | `slice39-regression-p08-t14-first-accepted` | Pass | 0 | 1 | 75.36624s | 129.890032s | - |
| p12 bad checksum solver-boundary regression | `slice39-regression-p12-t00-first-bad-checksum` | Pass | 0 | 1 | 41.68354s | 95.979229s | - |
| p12 sequence gap solver-boundary regression | `slice39-regression-p12-t00-first-sequence-gap` | Pass | 0 | 1 | 81.56656s | 196.56797s | - |
| p12 accepted solver-boundary regression | `slice39-regression-p12-t00-first-accepted` | Pass | 0 | 1 | 87.95634s | 147.755121s | - |
| slice20 representative (p20_t04 first_bad_checksum) | `slice39-slice20-representative` | Pass | 0 | 1 | 41.282166s | 97.824593s | - |
| slice21 representative (p00_t16 accepted_declared_length) | `slice39-slice21-representative` | Pass | 0 | 1 | 43.424s | 94.180242s | - |
| slice22 representative (p01_t17 accepted_bad_version) | `slice39-slice22-representative` | Pass | 0 | 1 | 77.80879s | 131.14019s | - |
| slice23 representative (p05_t07 first_sequence_gap) | `slice39-slice23-representative` | Pass | 0 | 1 | 26.988087s | 76.742151s | - |
| slice24 representative (p01_t00 first_bad_checksum) | `slice39-slice24-representative` | Pass | 0 | 1 | 23.56628s | 71.820261s | - |
| slice25 representative (p02_t00 first_accepted) | `slice39-slice25-representative` | Pass | 0 | 1 | 49.63714s | 99.932069s | - |
| slice26 representative (class payload24 accepted) | `slice39-slice26-representative` | Pass | 0 | 1 | 128.54669s | 185.490879s | - |
| slice27 representative (p03_t00 first_accepted) | `slice39-slice27-representative` | Pass | 0 | 1 | 71.116425s | 123.974418s | - |
| slice28 representative (p04_t00 first_bad_checksum) | `slice39-slice28-representative` | Pass | 0 | 1 | 25.09631s | 73.079627s | - |
| slice29 representative (p05_t00 first_bad_checksum) | `slice39-slice29-representative` | Pass | 0 | 1 | 27.57997s | 75.88071s | - |
| slice30 representative (p06_t00 first_bad_checksum) | `slice39-slice30-representative` | Pass | 0 | 1 | 27.018036s | 74.842994s | - |
| slice31 representative (p07_t00 first_bad_checksum) | `slice39-slice31-representative` | Pass | 0 | 1 | 28.772268s | 77.778696s | - |
| slice32 representative (p08_t00 first_bad_checksum) | `slice39-slice32-representative` | Pass | 0 | 1 | 28.654823s | 77.298421s | - |
| slice33 representative (p09_t00 first_bad_checksum) | `slice39-slice33-representative` | Pass | 0 | 1 | 29.822927s | 78.754203s | - |
| slice34 representative (p10_t00 first_bad_checksum) | `slice39-slice34-representative` | Pass | 0 | 1 | 30.206615s | 78.374376s | - |
| slice35 representative (p11_t00 first_bad_checksum) | `slice39-slice35-representative` | Pass | 0 | 1 | 31.839092s | 80.710149s | - |
| slice36 representative (p12_t00 first_bad_checksum) | `slice39-slice36-representative` | Pass | 0 | 1 | 32.108177s | 66.376369s | - |
| slice37 representative (p12_t00 first_accepted) | `slice39-slice37-representative` | Pass | 0 | 1 | 69.49205s | 105.812105s | - |
| slice38 representative (p13_t00 first_bad_checksum) | `slice39-slice38-representative` | Pass | 0 | 1 | 34.267647s | 84.73822s | - |

pass 判定は exit 0、runner verdict pass、harnesses_matched=1、failed checks 0、raw log の `VERIFICATION:- SUCCESSFUL`、Verification Time 300秒以内をすべて満たす場合だけである。shell wall には compile/loading を含むため、Verification Time と区別する。zero-match、multi-match、external stop、timeout、OOM、inconclusive、solver crash、infrastructure failure、unwinding assertion failure は Pass にしない。

## cost policy

cost spike と external timeout は新規9 childでは観測されなかった。solo rerun、control 比較、solver probe は実施せず、予防的 solver 変更もない。

default CaDiCaL を canonical とし、新規 child へ予防的な kissat は付けていない。slice39 では kissat 等の solver 変更を全面的に禁止する。direct cargo/kani や direct `--solver` probe は auxiliary であり、coverage や canonical verdict には使わない。

## native lane

| command | exit | verdict | reason |
| --- | ---: | --- | --- |
| `mise run fmt-check` | 1 | InfrastructureFailure | Windows os error 206 |
| `mise exec -- cargo fmt -p synvelis-gateway -- --check` | 0 | Pass | - |
| `mise run check synvelis-gateway` | 0 | Pass | - |
| `mise run lint synvelis-gateway` | 0 | Pass | - |
| `mise run test synvelis-gateway` | 0 | Pass | - |
| `mise run test-formal` | 0 | Pass | - |
| `mise exec -- prek run --all-files` | 0 | Pass | - |

`mise run fmt-check` の Windows os error 206 は InfrastructureFailure であり proof failure や product failure ではない。package-scoped `mise exec -- cargo fmt -p synvelis-gateway -- --check` は補助証拠（canonical = mise）である。mirror worktree は使用していない。

## mutation / proof integrity

mutation id は `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE39`。accepted record payload copy を empty slice へ変え、native oracle と `trailing::outcomes::p03_t08::first_accepted` selective Kani で検出を確認する。verdict、hash、diff artifact、post-revert rerun は `mutation-runs.jsonl`・`slice39-payload-copy-mutation.diff`・`slice39-mutation-native*.log.gz`・対象 Kani artifact を正本とする。

## lane ledger / evidence integrity

lane ledger は `slice39-lane-ledger.md`、機械照合結果は `slice39-lane-audit.json` にある。全 Kani lane について ledger verdict、JSONL row、raw log artifact SHA-256、exit artifact integer、OS/arch、開始/終了 HEAD を照合し、mismatch は 0 件である。未実行 lane は Pass にせず Missing/NotRun として残す。evidence は文字列置換や stale log から作らず、実 lane 実行の raw artifact と JSONL から機械抽出した。抽出スクリプトは `slice39-finalize.py`、入力は `formal-proof-runs.jsonl`、`mutation-runs.jsonl`、各 `.log.gz`/`.exit`/`.metadata.json` である。

## fixed-point / dirty-worktree measurement

Kani lane と native lane は measurement surface を commit 済み HEAD に固定して実行した。slice39 formal proof row の distinct target HEAD は ['a1f506ed29d9ba7d0f256360a2ab46af1f3e8577'] である。evidence/docs-only commit 後の final head は自分自身の log に埋め込めないため、「final HEAD で実行した」とは記録しない。measurement surface diff の確認結果は `slice39-measurement-surface.md` に記録する。mutation mutant だけは意図的な dirty-worktree measurement であり、baseline/revert/mutant を混同しない。mutation 以外で dirty measurement と記録された row: ['slice39-postrevert-p03-t08-first-accepted']。

## 環境と直列性

すべての Kani lane は `KANI_JOBS=1`・直列である。実行前の WSL memory 観測は `slice39-wsl-precheck.txt`、regression 束の直前観測は `slice39-wsl-regression-precheck.txt` にある。いずれも available memory は約30 GiB で、memory-heavy CBMC/Kani process はなかった。audio-lens#274、他の Kani slice、手動 CBMC と同時実行していない。各 artifact の `.process.jsonl.gz` に process tree、sampled RSS、external timeout の有無を残した。sampled RSS は exact peak ではない。slice39 lane の最大 sampled tree RSS は 6167368 KiB、最大 sampled CBMC RSS は 3633528 KiB だった。runner observability（内蔵 peak memory、詳細 cause classifier）は lease 外残件である。

## 残件

- K-GJ-01 全域は Required / NotRun。T=0、T=8、T=14 系列にも残余 parent がある。
- p14_t00 は high cost risk、p03_t08 と p06_t14 は medium cost risk であり、300秒境界近傍または timeout が出た場合の再発リスクは actual verdict に従って残る。
- slice37 で採用済みの p12_t00 accepted kissat は solver-specific cost への既存依存であり、slice39 では変更していない。
- cost 支配因は未確定であり、runner の solver 入口、cause classifier、exact peak memory 計測は lease 外の整備残件である。
- docs index は Coordinator が統合時に整備する。
- 全域 Sync Commit は K-GJ-01 が全域 Pass しない限り更新しない。

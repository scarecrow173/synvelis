# slice47 report — K-GJ-01 gateway replay proof decomposition

生成時刻: 2026-12-10T22:43:43.255752Z

## 対象と保証範囲

slice47 では、fixed-length short-tail の3 parent `trailing::p15::t00`（n=35, high cost risk）、`trailing::p02::t08`（n=30, medium cost risk）、`trailing::p05::t14`（n=39, medium cost risk）を、既存 `short_tail_outcomes!` macro invocation の追加だけで first outcome shard へ coverage-preserving に分解した。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。solver attribute、solver 導入、runner solver 入口変更はない。

K-GJ-01 全域、44 byte 超、cap 近傍、allocation failure、file/FS/recovery、Authorization/Recovery、製品全体保証、全域 Sync Commit はこの slice の保証範囲外である。今回の保証は固定長入力の short-tail outcome shard と selective regression に限る。

## verdict 要約

- 新規9 child: 9 Pass / 0 Fail / 0 NotRun-or-Missing。
- coverage accounting: 529 rows・219 Pass / 310 Required-or-NotRun / 0 Fail（全件 Pass 時の期待は529 rows・219 Pass / 310 Required-or-NotRun / 0 Fail）。
- mutation: killed（native detected=yes, Kani detected=yes, byte_equal=yes, post native exit=0, post Kani=passed）。
- production `journal.rs` 恒久 diff: なし。mutation 用の一時 diff だけを使い、byte-exact revert を確認対象とする。
- regression missing: 0、regression non-Pass: 0。
- lane ledger と raw log/exit artifact の機械一致 mismatch: 0。

## coverage accounting

baseline は slice39 coverage audit の 523 rows・210 Pass / 313 Required-or-NotRun / 0 Fail を直接使う。slice40〜46 は authorization/recovery 系で trailing replay matrix を変更していないため、slice39 merged coverage をそのまま baseline にする。slice39 baseline への historical artifact correction はない。slice47-target-audit.json の freeze sequencing 訂正は slice47-target-audit-correction.md に記録する。

親3行を外し子9行を加える。actual verdict に従う merged coverage は 529 rows・219 Pass / 310 Required-or-NotRun / 0 Fail で、short-tail Required/NotRun は 227 件である。親/子/diagnostic run、solo rerun、control、solver probe、mutation run は coverage に二重計上しない。

## Kani lane

| lane | receipt | verdict | exit | matched | Verification Time | shell wall | cause |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| new p15_t00 first_bad_checksum | `slice47-p15-t00-first-bad-checksum` | Pass | 0 | 1 | 48.910652s | 79.969206s | - |
| new p15_t00 first_sequence_gap | `slice47-p15-t00-first-sequence-gap` | Pass | 0 | 1 | 50.05093s | 97.417751s | - |
| new p15_t00 first_accepted | `slice47-p15-t00-first-accepted` | Pass | 0 | 1 | 195.93936s | 235.091946s | - |
| new p02_t08 first_bad_checksum | `slice47-p02-t08-first-bad-checksum` | Pass | 0 | 1 | 29.719479s | 70.826014s | - |
| new p02_t08 first_sequence_gap | `slice47-p02-t08-first-sequence-gap` | Pass | 0 | 1 | 29.25684s | 62.623807s | - |
| new p02_t08 first_accepted | `slice47-p02-t08-first-accepted` | Pass | 0 | 1 | 96.7381s | 131.767365s | - |
| new p05_t14 first_bad_checksum | `slice47-p05-t14-first-bad-checksum` | Pass | 0 | 1 | 78.34663s | 148.758904s | - |
| new p05_t14 first_sequence_gap | `slice47-p05-t14-first-sequence-gap` | Pass | 0 | 1 | 108.36179s | 194.321335s | - |
| new p05_t14 first_accepted | `slice47-p05-t14-first-accepted` | Pass | 0 | 1 | 62.147186s | 96.418318s | - |
| len00 single regression | `slice47-exact-len00-single` | Pass | 0 | 1 | 2.458125s | 187.046509s | - |
| len01 single regression | `slice47-exact-len01-single` | Pass | 0 | 1 | 1.762724s | 146.927718s | - |
| bad header regression | `slice47-bad-header` | Pass | 0 | 1 | 40.66654s | 232.432915s | - |
| incomplete first regression | `slice47-incomplete-first` | Pass | 0 | 1 | 20.447926s | 131.768375s | - |
| K-GJ-02 regression | `slice47-kgj02` | Pass | 0 | 1 | 33.782s | 65.929242s | - |
| K-GJ-03 regression | `slice47-kgj03` | Pass | 0 | 1 | 25.310633s | 58.029499s | - |
| class outcome regression | `slice47-class-p00-bad-checksum` | Pass | 0 | 1 | 25.660833s | 58.949967s | - |
| p11 accepted representative | `slice47-regression-p11-t00-first-accepted` | Pass | 0 | 1 | 79.517075s | 114.700528s | - |
| p05 accepted representative | `slice47-regression-p05-t08-first-accepted` | Pass | 0 | 1 | 63.780636s | 98.391138s | - |
| p08 accepted representative | `slice47-regression-p08-t14-first-accepted` | Pass | 0 | 1 | 82.48141s | 117.606493s | - |
| p12 bad checksum solver-boundary regression | `slice47-regression-p12-t00-first-bad-checksum` | Pass | 0 | 1 | 33.32078s | 66.285098s | - |
| p12 sequence gap solver-boundary regression | `slice47-regression-p12-t00-first-sequence-gap` | Pass | 0 | 1 | 33.800182s | 66.44257s | - |
| p12 accepted solver-boundary regression | `slice47-regression-p12-t00-first-accepted` | Pass | 0 | 1 | 72.84002s | 107.533449s | - |
| slice20 representative (p20_t04 first_bad_checksum) | `slice47-slice20-representative` | Pass | 0 | 1 | 65.20759s | 97.144463s | - |
| slice21 representative (p00_t16 accepted_declared_length) | `slice47-slice21-representative` | Pass | 0 | 1 | 56.639954s | 94.816344s | - |
| slice22 representative (p01_t17 accepted_bad_version) | `slice47-slice22-representative` | Pass | 0 | 1 | 188.73409s | 232.144201s | - |
| slice23 representative (p05_t07 first_sequence_gap) | `slice47-slice23-representative` | Pass | 0 | 1 | 35.614906s | 71.765259s | - |
| slice24 representative (p01_t00 first_bad_checksum) | `slice47-slice24-representative` | Pass | 0 | 1 | 27.211918s | 61.066492s | - |
| slice25 representative (p02_t00 first_accepted) | `slice47-slice25-representative` | Pass | 0 | 1 | 97.755486s | 133.619177s | - |
| slice26 representative (class payload24 accepted) | `slice47-slice26-representative` | Pass | 0 | 1 | 132.44415s | 170.089666s | - |
| slice27 representative (p03_t00 first_accepted) | `slice47-slice27-representative` | Pass | 0 | 1 | 163.40593s | 203.196165s | - |
| slice28 representative (p04_t00 first_bad_checksum) | `slice47-slice28-representative` | Pass | 0 | 1 | 116.72504s | 238.228005s | - |
| slice29 representative (p05_t00 first_bad_checksum) | `slice47-slice29-representative` | Pass | 0 | 1 | 119.151596s | 312.074918s | - |
| slice30 representative (p06_t00 first_bad_checksum) | `slice47-slice30-representative` | Pass | 0 | 1 | 112.690056s | 189.925977s | - |
| slice31 representative (p07_t00 first_bad_checksum) | `slice47-slice31-representative` | Pass | 0 | 1 | 53.71596s | 89.722764s | - |
| slice32 representative (p08_t00 first_bad_checksum) | `slice47-slice32-representative` | Pass | 0 | 1 | 37.11715s | 230.424383s | - |
| slice33 representative (p09_t00 first_bad_checksum) | `slice47-slice33-representative` | Pass | 0 | 1 | 69.56934s | 162.366651s | - |
| slice34 representative (p10_t00 first_bad_checksum) | `slice47-slice34-representative` | Pass | 0 | 1 | 36.09053s | 114.419634s | - |
| slice35 representative (p11_t00 first_bad_checksum) | `slice47-slice35-representative` | Pass | 0 | 1 | 124.23891s | 161.805646s | - |
| slice36 representative (p12_t00 first_bad_checksum) | `slice47-slice36-representative` | Pass | 0 | 1 | 36.01939s | 113.12183s | - |
| slice37 representative (p12_t00 first_accepted) | `slice47-slice37-representative` | Pass | 0 | 1 | 82.63102s | 117.292904s | - |
| slice38 representative (p13_t00 first_bad_checksum) | `slice47-slice38-representative` | Pass | 0 | 1 | 38.425243s | 72.7102s | - |
| slice39 representative (p14_t00 first_bad_checksum) | `slice47-slice39-representative` | Pass | 0 | 1 | 37.23643s | 69.456545s | - |

pass 判定は exit 0、runner verdict pass、harnesses_matched=1、failed checks 0、raw log の `VERIFICATION:- SUCCESSFUL`、Verification Time 300秒以内をすべて満たす場合だけである。shell wall には compile/loading を含むため、Verification Time と区別する。zero-match、multi-match、external stop、timeout、OOM、inconclusive、solver crash、infrastructure failure、unwinding assertion failure は Pass にしない。

## cost policy

lane 並列実行中に external CBMC timeout（Resource Limit / external CBMC timeout）が `slice47-slice26-representative`、`slice47-p05-t14-first-accepted`、`slice47-slice27-representative` で観測された。該当 lane は artifact を破棄して serial で再実行し、dedup 後の verdict はすべて Pass である。再実行の Verification Time は 62.1〜163.4 秒 で 300 秒 budget を下回り、cost spike は再現しなかった。control 比較、solver probe、予防的 solver 変更はない。

default CaDiCaL を canonical とし、新規 child へ予防的な kissat は付けていない。slice47 では kissat 等の solver 変更を全面的に禁止する。direct cargo/kani や direct `--solver` probe は auxiliary であり、coverage や canonical verdict には使わない。

## native lane

| command | exit | verdict | reason |
| --- | ---: | --- | --- |
| `mise run fmt-check` | 0 | Pass | - |
| `mise exec -- cargo fmt -p synvelis-gateway -- --check` | 0 | Pass | - |
| `mise run check synvelis-gateway` | 0 | Pass | - |
| `mise run lint synvelis-gateway` | 0 | Pass | - |
| `mise run test synvelis-gateway` | 0 | Pass | - |
| `mise run test-formal` | 0 | Pass | - |
| `mise exec -- prek run --all-files` | 0 | Pass | - |

`mise run fmt-check` の Windows os error 206 は InfrastructureFailure であり proof failure や product failure ではない。package-scoped `mise exec -- cargo fmt -p synvelis-gateway -- --check` は補助証拠（canonical = mise）である。mirror worktree は使用していない。

## mutation / proof integrity

mutation id は `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE47`。accepted record payload copy を empty slice へ変え、native oracle と `trailing::outcomes::p02_t08::first_accepted` selective Kani で検出を確認する。verdict、hash、diff artifact、post-revert rerun は `mutation-runs.jsonl`・`slice47-payload-copy-mutation.diff`・`slice47-mutation-native*.log.gz`・対象 Kani artifact を正本とする。

## lane ledger / evidence integrity

lane ledger は `slice47-lane-ledger.md`、機械照合結果は `slice47-lane-audit.json` にある。全 Kani lane について ledger verdict、JSONL row、raw log artifact SHA-256、exit artifact integer、OS/arch、開始/終了 HEAD を照合し、mismatch は 0 件である。未実行 lane は Pass にせず Missing/NotRun として残す。evidence は文字列置換や stale log から作らず、実 lane 実行の raw artifact と JSONL から機械抽出した。抽出スクリプトは `slice47-finalize.py`、入力は `formal-proof-runs.jsonl`、`mutation-runs.jsonl`、各 `.log.gz`/`.exit`/`.metadata.json` である。

## fixed-point / dirty-worktree measurement

Kani lane と native lane は measurement surface を commit 済み HEAD に固定して実行した。slice47 formal proof row の distinct target HEAD は ['0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac'] である。evidence/docs-only commit 後の final head は自分自身の log に埋め込めないため、「final HEAD で実行した」とは記録しない。measurement surface diff の確認結果は `slice47-measurement-surface.md` に記録する。mutation mutant だけは意図的な dirty-worktree measurement であり、baseline/revert/mutant を混同しない。mutation 以外で dirty measurement と記録された row: ['slice47-postrevert-p02-t08-first-accepted']。

## 環境と直列性

各 Kani lane は `KANI_JOBS=1` で実行した。lane 間は最大2 stream の並列で開始し、external timeout を観測した以降の残 lane と rerun は serial で実行した。実行前の WSL memory 観測は `slice47-wsl-precheck.txt`、regression 束の直前観測は `slice47-wsl-regression-precheck.txt` にある。いずれも available memory は約30 GiB で、memory-heavy CBMC/Kani process はなかった。audio-lens#274、他の Kani slice、手動 CBMC と同時実行していない。各 artifact の `.process.jsonl.gz` に process tree、sampled RSS、external timeout の有無を残した。sampled RSS は exact peak ではない。slice47 lane の最大 sampled tree RSS は 6416184 KiB、最大 sampled CBMC RSS は 3694316 KiB だった。runner observability（内蔵 peak memory、詳細 cause classifier）は lease 外残件である。

## 残件

- K-GJ-01 全域は Required / NotRun。T=0、T=8、T=14 系列にも残余 parent がある。
- p15_t00 は high cost risk、p02_t08 と p05_t14 は medium cost risk であり、300秒境界近傍または timeout が出た場合の再発リスクは actual verdict に従って残る。
- slice37 で採用済みの p12_t00 accepted kissat は solver-specific cost への既存依存であり、slice47 では変更していない。
- cost 支配因は未確定であり、runner の solver 入口、cause classifier、exact peak memory 計測は lease 外の整備残件である。
- docs index は Coordinator が統合時に整備する。
- 全域 Sync Commit は K-GJ-01 が全域 Pass しない限り更新しない。

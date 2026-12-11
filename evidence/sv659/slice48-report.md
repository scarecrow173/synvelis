# slice48 report — K-GJ-01 gateway replay proof decomposition (T=8 series completion)

生成時刻: 2026-12-11T02:46:54.014790Z

## 対象と保証範囲

slice48 では、fixed-length short-tail の2 parent `trailing::p01::t08`（n=29, medium cost risk）、`trailing::p00::t08`（n=28, medium cost risk）を、既存 `short_tail_outcomes!` macro invocation の追加だけで first outcome shard へ coverage-preserving に分解した。両 parent は T=8 系列（P00〜P16）の残り全件であり、本 slice の6 child がすべて Pass すれば T=8 系列は slice34 の T=15 系列に続く2番目の完結系列となる。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。solver attribute、solver 導入、runner solver 入口変更はない。

K-GJ-01 全域、44 byte 超、cap 近傍、allocation failure、file/FS/recovery、Authorization/Recovery、製品全体保証、全域 Sync Commit はこの slice の保証範囲外である。今回の保証は固定長入力の short-tail outcome shard と selective regression に限る。

## verdict 要約

- 新規6 child: 6 Pass / 0 Fail / 0 NotRun-or-Missing。
- coverage accounting: 533 rows・225 Pass / 308 Required-or-NotRun / 0 Fail（全件 Pass 時の期待は533 rows・225 Pass / 308 Required-or-NotRun / 0 Fail）。
- mutation: killed（native detected=yes, Kani detected=yes, byte_equal=yes, post native exit=0, post Kani=passed）。
- production `journal.rs` 恒久 diff: なし。mutation 用の一時 diff だけを使い、byte-exact revert を確認対象とする。
- regression missing: 0、regression non-Pass: 0。
- lane ledger と raw log/exit artifact の機械一致 mismatch: 0。

## coverage accounting

baseline は slice47 coverage audit の 529 rows・219 Pass / 310 Required-or-NotRun / 0 Fail を直接使う。slice47 は K-GJ-01 short-tail のみを変更し他行へ影響しないため merged coverage をそのまま baseline にする。新たな historical artifact correction はない。

親2行を外し子6行を加える。actual verdict に従う merged coverage は 533 rows・225 Pass / 308 Required-or-NotRun / 0 Fail で、short-tail Required/NotRun は 225 件である。親/子/diagnostic run、solo rerun、control、solver probe、mutation run は coverage に二重計上しない。

## Kani lane

| lane | receipt | verdict | exit | matched | Verification Time | shell wall | cause |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| new p01_t08 first_bad_checksum | `slice48-p01-t08-first-bad-checksum` | Pass | 0 | 1 | 27.944168s | 316.269857s | - |
| new p01_t08 first_sequence_gap | `slice48-p01-t08-first-sequence-gap` | Pass | 0 | 1 | 110.43689s | 173.121615s | - |
| new p01_t08 first_accepted | `slice48-p01-t08-first-accepted` | Pass | 0 | 1 | 59.470806s | 321.873122s | - |
| new p00_t08 first_bad_checksum | `slice48-p00-t08-first-bad-checksum` | Pass | 0 | 1 | 26.639042s | 79.20019s | - |
| new p00_t08 first_sequence_gap | `slice48-p00-t08-first-sequence-gap` | Pass | 0 | 1 | 50.35374s | 119.369822s | - |
| new p00_t08 first_accepted | `slice48-p00-t08-first-accepted` | Pass | 0 | 1 | 29.534748s | 299.523208s | - |
| len00 single regression | `slice48-exact-len00-single` | Pass | 0 | 1 | 0.579791s | 61.104818s | - |
| len01 single regression | `slice48-exact-len01-single` | Pass | 0 | 1 | 0.813703s | 55.231358s | - |
| bad header regression | `slice48-bad-header` | Pass | 0 | 1 | 13.783189s | 92.851008s | - |
| incomplete first regression | `slice48-incomplete-first` | Pass | 0 | 1 | 15.334511s | 70.348767s | - |
| K-GJ-02 regression | `slice48-kgj02` | Pass | 0 | 1 | 41.248386s | 133.239553s | - |
| K-GJ-03 regression | `slice48-kgj03` | Pass | 0 | 1 | 50.86051s | 128.66294s | - |
| class outcome regression | `slice48-class-p00-bad-checksum` | Pass | 0 | 1 | 31.675299s | 92.101166s | - |
| p11 accepted representative | `slice48-regression-p11-t00-first-accepted` | Pass | 0 | 1 | 119.052986s | 194.739046s | - |
| p05 accepted representative | `slice48-regression-p05-t08-first-accepted` | Pass | 0 | 1 | 103.75304s | 232.210861s | - |
| p08 accepted representative | `slice48-regression-p08-t14-first-accepted` | Pass | 0 | 1 | 131.29248s | 213.006471s | - |
| p12 bad checksum solver-boundary regression | `slice48-regression-p12-t00-first-bad-checksum` | Pass | 0 | 1 | 36.788116s | 105.808844s | - |
| p12 sequence gap solver-boundary regression | `slice48-regression-p12-t00-first-sequence-gap` | Pass | 0 | 1 | 37.11939s | 100.441259s | - |
| p12 accepted solver-boundary regression | `slice48-regression-p12-t00-first-accepted` | Pass | 0 | 1 | 151.3151s | 214.743531s | - |
| slice20 representative (p20_t04 first_bad_checksum) | `slice48-slice20-representative` | Pass | 0 | 1 | 49.142933s | 339.263429s | - |
| slice21 representative (p00_t16 accepted_declared_length) | `slice48-slice21-representative` | Pass | 0 | 1 | 217.22466s | 325.377424s | - |
| slice22 representative (p01_t17 accepted_bad_version) | `slice48-slice22-representative` | Pass | 0 | 1 | 95.03659s | 217.474158s | - |
| slice23 representative (p05_t07 first_sequence_gap) | `slice48-slice23-representative` | Pass | 0 | 1 | 56.509933s | 131.374329s | - |
| slice24 representative (p01_t00 first_bad_checksum) | `slice48-slice24-representative` | Pass | 0 | 1 | 30.97033s | 298.481015s | - |
| slice25 representative (p02_t00 first_accepted) | `slice48-slice25-representative` | Pass | 0 | 1 | 71.71007s | 134.331542s | - |
| slice26 representative (class payload24 accepted) | `slice48-slice26-representative` | Pass | 0 | 1 | 218.37283s | 302.637791s | - |
| slice27 representative (p03_t00 first_accepted) | `slice48-slice27-representative` | Pass | 0 | 1 | 104.36015s | 189.334285s | - |
| slice28 representative (p04_t00 first_bad_checksum) | `slice48-slice28-representative` | Pass | 0 | 1 | 35.81527s | 110.53831s | - |
| slice29 representative (p05_t00 first_bad_checksum) | `slice48-slice29-representative` | Pass | 0 | 1 | 39.88445s | 110.328316s | - |
| slice30 representative (p06_t00 first_bad_checksum) | `slice48-slice30-representative` | Pass | 0 | 1 | 40.399242s | 153.657622s | - |
| slice31 representative (p07_t00 first_bad_checksum) | `slice48-slice31-representative` | Pass | 0 | 1 | 49.553867s | 138.218166s | - |
| slice32 representative (p08_t00 first_bad_checksum) | `slice48-slice32-representative` | Pass | 0 | 1 | 68.42646s | 135.907487s | - |
| slice33 representative (p09_t00 first_bad_checksum) | `slice48-slice33-representative` | Pass | 0 | 1 | 34.25079s | 98.569296s | - |
| slice34 representative (p10_t00 first_bad_checksum) | `slice48-slice34-representative` | Pass | 0 | 1 | 35.232006s | 100.062067s | - |
| slice35 representative (p11_t00 first_bad_checksum) | `slice48-slice35-representative` | Pass | 0 | 1 | 82.20206s | 143.186996s | - |
| slice36 representative (p12_t00 first_bad_checksum) | `slice48-slice36-representative` | Pass | 0 | 1 | 40.486046s | 89.456506s | - |
| slice37 representative (p12_t00 first_accepted) | `slice48-slice37-representative` | Pass | 0 | 1 | 108.1529s | 183.408951s | - |
| slice38 representative (p13_t00 first_bad_checksum) | `slice48-slice38-representative` | Pass | 0 | 1 | 120.86919s | 233.21483s | - |
| slice39 representative (p14_t00 first_bad_checksum) | `slice48-slice39-representative` | Pass | 0 | 1 | 157.02922s | 350.36806s | - |
| slice47 representative (p15_t00 first_bad_checksum) | `slice48-slice47-representative` | Pass | 0 | 1 | 43.88797s | 126.264672s | - |

pass 判定は exit 0、runner verdict pass、harnesses_matched=1、failed checks 0、raw log の `VERIFICATION:- SUCCESSFUL`、Verification Time 300秒以内をすべて満たす場合だけである。shell wall には compile/loading を含むため、Verification Time と区別する。zero-match、multi-match、external stop、timeout、OOM、inconclusive、solver crash、infrastructure failure、unwinding assertion failure は Pass にしない。

## cost policy

lane 並列実行中に external CBMC timeout（Resource Limit / external CBMC timeout）が `slice48-slice26-representative` で観測された。該当 lane は artifact を破棄して serial で再実行し、dedup 後の verdict はすべて Pass である。再実行の Verification Time は 165.3〜218.4 秒 で 300 秒 budget を下回り、cost spike は再現しなかった。control 比較、solver probe、予防的 solver 変更はない。

default CaDiCaL を canonical とし、新規 child へ予防的な kissat は付けていない。slice48 でも kissat 等の solver 変更を全面的に禁止する。direct cargo/kani や direct `--solver` probe は auxiliary であり、coverage や canonical verdict には使わない。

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

mutation id は `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE48`。accepted record payload copy を empty slice へ変え、native oracle と `trailing::outcomes::p01_t08::first_accepted` selective Kani で検出を確認する。verdict、hash、diff artifact、post-revert rerun は `mutation-runs.jsonl`・`slice48-payload-copy-mutation.diff`・`slice48-mutation-native*.log.gz`・対象 Kani artifact を正本とする。

## lane ledger / evidence integrity

lane ledger は `slice48-lane-ledger.md`、機械照合結果は `slice48-lane-audit.json` にある。全 Kani lane について ledger verdict、JSONL row、raw log artifact SHA-256、exit artifact integer、OS/arch、開始/終了 HEAD を照合し、mismatch は 0 件である。未実行 lane は Pass にせず Missing/NotRun として残す。evidence は文字列置換や stale log から作らず、実 lane 実行の raw artifact と JSONL から機械抽出した。抽出スクリプトは `slice48-finalize.py`、入力は `formal-proof-runs.jsonl`、`mutation-runs.jsonl`、各 `.log.gz`/`.exit`/`.metadata.json` である。

## fixed-point / dirty-worktree measurement

Kani lane と native lane は measurement surface を commit 済み HEAD に固定して実行した。slice48 formal proof row の distinct target HEAD は ['cb544403a84779ba1e19f582849599d814062a5e'] である。evidence/docs-only commit 後の final head は自分自身の log に埋め込めないため、「final HEAD で実行した」とは記録しない。measurement surface diff の確認結果は `slice48-measurement-surface.md` に記録する。mutation mutant だけは意図的な dirty-worktree measurement であり、baseline/revert/mutant を混同しない。mutation 以外で dirty measurement と記録された row: ['slice48-exact-len00-single', 'slice48-p01-t08-first-bad-checksum', 'slice48-exact-len01-single', 'slice48-p01-t08-first-sequence-gap', 'slice48-bad-header', 'slice48-incomplete-first', 'slice48-p01-t08-first-accepted', 'slice48-kgj02', 'slice48-p00-t08-first-bad-checksum', 'slice48-kgj03', 'slice48-p00-t08-first-sequence-gap', 'slice48-class-p00-bad-checksum', 'slice48-p00-t08-first-accepted', 'slice48-regression-p05-t08-first-accepted', 'slice48-slice27-representative', 'slice48-slice28-representative', 'slice48-regression-p08-t14-first-accepted', 'slice48-slice29-representative', 'slice48-regression-p12-t00-first-bad-checksum', 'slice48-slice30-representative', 'slice48-regression-p12-t00-first-sequence-gap', 'slice48-slice31-representative', 'slice48-slice32-representative', 'slice48-regression-p12-t00-first-accepted', 'slice48-slice33-representative', 'slice48-slice20-representative', 'slice48-slice34-representative', 'slice48-slice21-representative', 'slice48-slice35-representative', 'slice48-slice36-representative', 'slice48-slice22-representative', 'slice48-slice37-representative', 'slice48-slice23-representative', 'slice48-slice24-representative', 'slice48-slice38-representative', 'slice48-slice39-representative', 'slice48-slice25-representative', 'slice48-slice47-representative', 'slice48-slice26-representative', 'slice48-regression-p11-t00-first-accepted', 'slice48-postrevert-p01-t08-first-accepted']。

## 環境と直列性

各 Kani lane は `KANI_JOBS=1` で実行した。lane 間は最大2 stream の並列で開始し、external timeout を観測した以降の残 lane と rerun は serial で実行した。実行前の WSL memory 観測は `slice48-wsl-precheck.txt`、regression 束の直前観測は `slice48-wsl-regression-precheck.txt` にある。いずれも available memory は約30 GiB で、memory-heavy CBMC/Kani process はなかった。audio-lens#274、他の Kani slice、手動 CBMC と同時実行していない。各 artifact の `.process.jsonl.gz` に process tree、sampled RSS、external timeout の有無を残した。sampled RSS は exact peak ではない。slice48 lane の最大 sampled tree RSS は 6652960 KiB、最大 sampled CBMC RSS は 3690704 KiB だった。runner observability（内蔵 peak memory、詳細 cause classifier）は lease 外残件である。

## 残件

- K-GJ-01 全域は Required / NotRun。T=0、T=14 系列などに残余 parent がある。
- p01_t08 と p00_t08 は medium cost risk であり、300秒境界近傍または timeout が出た場合の再発リスクは actual verdict に従って残る。
- slice37 で採用済みの p12_t00 accepted kissat は solver-specific cost への既存依存であり、slice48 では変更していない。
- cost 支配因は未確定であり、runner の solver 入口、cause classifier、exact peak memory 計測は lease 外の整備残件である。
- docs index は Coordinator が統合時に整備する。
- 全域 Sync Commit は K-GJ-01 が全域 Pass しない限り更新しない。

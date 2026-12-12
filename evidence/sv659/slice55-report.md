# slice55 report — K-GJ-01 gateway replay proof decomposition (T=10 series completion)

生成時刻: 2026-12-12T08:23:47.770467Z

## 対象と保証範囲

slice55 では、fixed-length short-tail（`T < 16`）の15 parent `trailing::p14::t10`（n=44）から `trailing::p00::t10`（n=30）まで全15件（いずれも medium cost risk）を、既存 `short_tail_outcomes!` macro invocation の追加だけで first outcome shard へ coverage-preserving に分解した。T=10 系列（P00〜P14）の残り全件であり、分解・直接 Pass 済みの parent はない。本 slice の45 child がすべて Pass すれば T=10 系列は slice34 の T=15 系列、slice48 の T=8 系列、slice49 の T=14 系列、slice50 の T=0 系列、slice51 の T=19 header-only 系列、slice52 の T=13 系列、slice53 の T=12 系列、slice54 の T=11 系列に続く完結系列となる。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。solver attribute、solver 導入、runner solver 入口変更はない。

slice54（PR #988、T=11 系列）は merge 済みであり、本 slice は merge 後の origin/main 99865614 を直接 base として lane を実行した。対象 parent は重複しない。coverage baseline は slice54 coverage audit の merged coverage（659行・406 Pass / 253 Required-or-NotRun / 0 Fail、PR #988 時点）をそのまま引き継ぐ。

K-GJ-01 全域、44 byte 超、cap 近傍、allocation failure、file/FS/recovery、Authorization/Recovery、製品全体保証、全域 Sync Commit はこの slice の保証範囲外である。今回の保証は固定長入力の short-tail outcome shard と selective regression に限る。

## verdict 要約

- 新規45 child: 45 Pass / 0 Fail / 0 NotRun-or-Missing。
- coverage accounting: 689 rows・451 Pass / 238 Required-or-NotRun / 0 Fail（全件 Pass 時の期待は689 rows・451 Pass / 238 Required-or-NotRun / 0 Fail）。
- mutation: killed（native detected=yes, Kani detected=yes, byte_equal=yes, post native exit=0, post Kani=passed）。
- production `journal.rs` 恒久 diff: なし。mutation 用の一時 diff だけを使い、byte-exact revert を確認対象とする。
- regression missing: 0、regression non-Pass: 0。
- lane ledger と raw log/exit artifact の機械一致 mismatch: 0。

## coverage accounting

baseline は slice54 coverage audit の merged coverage 659 rows・406 Pass / 253 Required-or-NotRun / 0 Fail（PR #988 時点）を直接使う。slice55 の対象選定と freeze は merge 済み origin/main 99865614 で実施した。新たな historical artifact correction はない。

親15行を外し子45行を加える。actual verdict に従う merged coverage は 689 rows・451 Pass / 238 Required-or-NotRun / 0 Fail で、short-tail Required/NotRun は 159 件、header-only（T16〜T19 fixed-length parent）Required/NotRun は 20 件である。親/子/diagnostic run、solo rerun、control、solver probe、mutation run は coverage に二重計上しない。

## Kani lane

| lane | receipt | verdict | exit | matched | Verification Time | shell wall | cause |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| new p14_t10 first_bad_checksum | `slice55-p14-t10-first-bad-checksum` | Pass | 0 | 1 | 36.598156s | 149.264925s | - |
| new p14_t10 first_sequence_gap | `slice55-p14-t10-first-sequence-gap` | Pass | 0 | 1 | 35.61449s | 88.959935s | - |
| new p14_t10 first_accepted | `slice55-p14-t10-first-accepted` | Pass | 0 | 1 | 85.41503s | 144.798989s | - |
| new p13_t10 first_bad_checksum | `slice55-p13-t10-first-bad-checksum` | Pass | 0 | 1 | 34.860203s | 88.987892s | - |
| new p13_t10 first_sequence_gap | `slice55-p13-t10-first-sequence-gap` | Pass | 0 | 1 | 34.718994s | 88.489896s | - |
| new p13_t10 first_accepted | `slice55-p13-t10-first-accepted` | Pass | 0 | 1 | 86.77981s | 146.638736s | - |
| new p12_t10 first_bad_checksum | `slice55-p12-t10-first-bad-checksum` | Pass | 0 | 1 | 33.149414s | 87.047396s | - |
| new p12_t10 first_sequence_gap | `slice55-p12-t10-first-sequence-gap` | Pass | 0 | 1 | 33.739697s | 88.122012s | - |
| new p12_t10 first_accepted | `slice55-p12-t10-first-accepted` | Pass | 0 | 1 | 174.00584s | 243.079333s | - |
| new p11_t10 first_bad_checksum | `slice55-p11-t10-first-bad-checksum` | Pass | 0 | 1 | 33.37259s | 127.548062s | - |
| new p11_t10 first_sequence_gap | `slice55-p11-t10-first-sequence-gap` | Pass | 0 | 1 | 34.37678s | 90.082899s | - |
| new p11_t10 first_accepted | `slice55-p11-t10-first-accepted` | Pass | 0 | 1 | 96.361824s | 159.827233s | - |
| new p10_t10 first_bad_checksum | `slice55-p10-t10-first-bad-checksum` | Pass | 0 | 1 | 32.407658s | 87.004004s | - |
| new p10_t10 first_sequence_gap | `slice55-p10-t10-first-sequence-gap` | Pass | 0 | 1 | 38.228817s | 108.031321s | - |
| new p10_t10 first_accepted | `slice55-p10-t10-first-accepted` | Pass | 0 | 1 | 78.69444s | 140.712559s | - |
| new p09_t10 first_bad_checksum | `slice55-p09-t10-first-bad-checksum` | Pass | 0 | 1 | 32.83025s | 87.416147s | - |
| new p09_t10 first_sequence_gap | `slice55-p09-t10-first-sequence-gap` | Pass | 0 | 1 | 34.178078s | 140.90195s | - |
| new p09_t10 first_accepted | `slice55-p09-t10-first-accepted` | Pass | 0 | 1 | 131.9675s | 201.3589s | - |
| new p08_t10 first_bad_checksum | `slice55-p08-t10-first-bad-checksum` | Pass | 0 | 1 | 40.36681s | 120.313706s | - |
| new p08_t10 first_sequence_gap | `slice55-p08-t10-first-sequence-gap` | Pass | 0 | 1 | 42.291523s | 120.301248s | - |
| new p08_t10 first_accepted | `slice55-p08-t10-first-accepted` | Pass | 0 | 1 | 112.647675s | 201.411363s | - |
| new p07_t10 first_bad_checksum | `slice55-p07-t10-first-bad-checksum` | Pass | 0 | 1 | 35.974216s | 106.781691s | - |
| new p07_t10 first_sequence_gap | `slice55-p07-t10-first-sequence-gap` | Pass | 0 | 1 | 32.97188s | 88.829903s | - |
| new p07_t10 first_accepted | `slice55-p07-t10-first-accepted` | Pass | 0 | 1 | 133.3086s | 278.708767s | - |
| new p06_t10 first_bad_checksum | `slice55-p06-t10-first-bad-checksum` | Pass | 0 | 1 | 30.849096s | 86.659518s | - |
| new p06_t10 first_sequence_gap | `slice55-p06-t10-first-sequence-gap` | Pass | 0 | 1 | 29.510956s | 83.423212s | - |
| new p06_t10 first_accepted | `slice55-p06-t10-first-accepted` | Pass | 0 | 1 | 78.46968s | 137.59741s | - |
| new p05_t10 first_bad_checksum | `slice55-p05-t10-first-bad-checksum` | Pass | 0 | 1 | 37.97689s | 134.925633s | - |
| new p05_t10 first_sequence_gap | `slice55-p05-t10-first-sequence-gap` | Pass | 0 | 1 | 32.022957s | 87.841725s | - |
| new p05_t10 first_accepted | `slice55-p05-t10-first-accepted` | Pass | 0 | 1 | 100.67472s | 162.589252s | - |
| new p04_t10 first_bad_checksum | `slice55-p04-t10-first-bad-checksum` | Pass | 0 | 1 | 27.713963s | 82.803076s | - |
| new p04_t10 first_sequence_gap | `slice55-p04-t10-first-sequence-gap` | Pass | 0 | 1 | 27.48087s | 83.109977s | - |
| new p04_t10 first_accepted | `slice55-p04-t10-first-accepted` | Pass | 0 | 1 | 65.89968s | 123.149721s | - |
| new p03_t10 first_bad_checksum | `slice55-p03-t10-first-bad-checksum` | Pass | 0 | 1 | 32.680214s | 89.363224s | - |
| new p03_t10 first_sequence_gap | `slice55-p03-t10-first-sequence-gap` | Pass | 0 | 1 | 26.870077s | 81.295516s | - |
| new p03_t10 first_accepted | `slice55-p03-t10-first-accepted` | Pass | 0 | 1 | 59.934086s | 116.714178s | - |
| new p02_t10 first_bad_checksum | `slice55-p02-t10-first-bad-checksum` | Pass | 0 | 1 | 25.293137s | 103.242223s | - |
| new p02_t10 first_sequence_gap | `slice55-p02-t10-first-sequence-gap` | Pass | 0 | 1 | 25.740835s | 79.046513s | - |
| new p02_t10 first_accepted | `slice55-p02-t10-first-accepted` | Pass | 0 | 1 | 55.949787s | 112.789056s | - |
| new p01_t10 first_bad_checksum | `slice55-p01-t10-first-bad-checksum` | Pass | 0 | 1 | 25.217443s | 78.313235s | - |
| new p01_t10 first_sequence_gap | `slice55-p01-t10-first-sequence-gap` | Pass | 0 | 1 | 24.823875s | 77.551632s | - |
| new p01_t10 first_accepted | `slice55-p01-t10-first-accepted` | Pass | 0 | 1 | 51.259224s | 110.738701s | - |
| new p00_t10 first_bad_checksum | `slice55-p00-t10-first-bad-checksum` | Pass | 0 | 1 | 21.401665s | 74.298012s | - |
| new p00_t10 first_sequence_gap | `slice55-p00-t10-first-sequence-gap` | Pass | 0 | 1 | 22.152828s | 73.774477s | - |
| new p00_t10 first_accepted | `slice55-p00-t10-first-accepted` | Pass | 0 | 1 | 22.50068s | 74.343897s | - |
| len00 single regression | `slice55-exact-len00-single` | Pass | 0 | 1 | 0.417185s | 50.549857s | - |
| len01 single regression | `slice55-exact-len01-single` | Pass | 0 | 1 | 3.265182s | 95.896314s | - |
| bad header regression | `slice55-bad-header` | Pass | 0 | 1 | 23.046825s | 153.674574s | - |
| incomplete first regression | `slice55-incomplete-first` | Pass | 0 | 1 | 13.792958s | 74.623667s | - |
| K-GJ-02 regression | `slice55-kgj02` | Pass | 0 | 1 | 38.15818s | 92.712227s | - |
| K-GJ-03 regression | `slice55-kgj03` | Pass | 0 | 1 | 25.687944s | 77.985766s | - |
| class outcome regression | `slice55-class-p00-bad-checksum` | Pass | 0 | 1 | 26.836943s | 79.4483s | - |
| p11 accepted representative | `slice55-regression-p11-t00-first-accepted` | Pass | 0 | 1 | 125.57281s | 189.541725s | - |
| p05 accepted representative | `slice55-regression-p05-t08-first-accepted` | Pass | 0 | 1 | 68.50333s | 127.500372s | - |
| p08 accepted representative | `slice55-regression-p08-t14-first-accepted` | Pass | 0 | 1 | 81.53153s | 140.899768s | - |
| p12 bad checksum solver-boundary regression | `slice55-regression-p12-t00-first-bad-checksum` | Pass | 0 | 1 | 34.921444s | 88.738614s | - |
| p12 sequence gap solver-boundary regression | `slice55-regression-p12-t00-first-sequence-gap` | Pass | 0 | 1 | 35.16982s | 88.861368s | - |
| p12 accepted solver-boundary regression | `slice55-regression-p12-t00-first-accepted` | Pass | 0 | 1 | 76.65716s | 135.529787s | - |
| slice20 representative (p20_t04 first_bad_checksum) | `slice55-slice20-representative` | Pass | 0 | 1 | 48.870483s | 104.804337s | - |
| slice21 representative (p00_t16 accepted_declared_length) | `slice55-slice21-representative` | Pass | 0 | 1 | 56.404396s | 127.447059s | - |
| slice22 representative (p01_t17 accepted_bad_version) | `slice55-slice22-representative` | Pass | 0 | 1 | 104.441765s | 181.302036s | - |
| slice23 representative (p05_t07 first_sequence_gap) | `slice55-slice23-representative` | Pass | 0 | 1 | 35.656418s | 104.770962s | - |
| slice24 representative (p01_t00 first_bad_checksum) | `slice55-slice24-representative` | Pass | 0 | 1 | 30.533398s | 97.441569s | - |
| slice25 representative (p02_t00 first_accepted) | `slice55-slice25-representative` | Pass | 0 | 1 | 72.530655s | 147.320529s | - |
| slice26 representative (class payload24 accepted) | `slice55-slice26-representative` | Pass | 0 | 1 | 159.12566s | 238.672544s | - |
| slice27 representative (p03_t00 first_accepted) | `slice55-slice27-representative` | Pass | 0 | 1 | 91.12293s | 159.620877s | - |
| slice28 representative (p04_t00 first_bad_checksum) | `slice55-slice28-representative` | Pass | 0 | 1 | 30.664736s | 94.869183s | - |
| slice29 representative (p05_t00 first_bad_checksum) | `slice55-slice29-representative` | Pass | 0 | 1 | 32.67636s | 96.099363s | - |
| slice30 representative (p06_t00 first_bad_checksum) | `slice55-slice30-representative` | Pass | 0 | 1 | 34.81446s | 98.178559s | - |
| slice31 representative (p07_t00 first_bad_checksum) | `slice55-slice31-representative` | Pass | 0 | 1 | 30.970022s | 98.642546s | - |
| slice32 representative (p08_t00 first_bad_checksum) | `slice55-slice32-representative` | Pass | 0 | 1 | 29.201475s | 80.173737s | - |
| slice33 representative (p09_t00 first_bad_checksum) | `slice55-slice33-representative` | Pass | 0 | 1 | 30.163204s | 82.348365s | - |
| slice34 representative (p10_t00 first_bad_checksum) | `slice55-slice34-representative` | Pass | 0 | 1 | 30.645172s | 82.214317s | - |
| slice35 representative (p11_t00 first_bad_checksum) | `slice55-slice35-representative` | Pass | 0 | 1 | 32.117172s | 84.282345s | - |
| slice36 representative (p12_t00 first_bad_checksum) | `slice55-slice36-representative` | Pass | 0 | 1 | 32.795307s | 68.244544s | - |
| slice37 representative (p12_t00 first_accepted) | `slice55-slice37-representative` | Pass | 0 | 1 | 69.99271s | 109.067244s | - |
| slice38 representative (p13_t00 first_bad_checksum) | `slice55-slice38-representative` | Pass | 0 | 1 | 34.778584s | 86.634948s | - |
| slice39 representative (p14_t00 first_bad_checksum) | `slice55-slice39-representative` | Pass | 0 | 1 | 35.07438s | 88.144296s | - |
| slice47 representative (p15_t00 first_bad_checksum) | `slice55-slice47-representative` | Pass | 0 | 1 | 62.59614s | 118.325931s | - |
| slice48 representative (p01_t08 first_bad_checksum) | `slice55-slice48-representative` | Pass | 0 | 1 | 23.023054s | 84.564518s | - |
| slice49 representative (p04_t14 first_bad_checksum) | `slice55-slice49-representative` | Pass | 0 | 1 | 25.79527s | 101.276072s | - |
| slice50 representative (p22_t00 first_accepted) | `slice55-slice50-representative` | Pass | 0 | 1 | 128.66223s | 218.445673s | - |
| slice51 representative (p03_t19 accepted_declared_length) | `slice55-slice51-representative` | Pass | 0 | 1 | 155.39287s | 222.992073s | - |
| slice52 representative (p11_t13 first_accepted) | `slice55-slice52-representative` | Pass | 0 | 1 | 94.984s | 153.576568s | - |
| slice53 representative (p12_t12 first_accepted) | `slice55-slice53-representative` | Pass | 0 | 1 | 95.44083s | 159.108231s | - |
| slice54 representative (p13_t11 first_accepted) | `slice55-slice54-representative` | Pass | 0 | 1 | 136.4612s | 204.732391s | - |

pass 判定は exit 0、runner verdict pass、harnesses_matched=1、failed checks 0、raw log の `VERIFICATION:- SUCCESSFUL`、Verification Time 300秒以内をすべて満たす場合だけである。shell wall には compile/loading を含むため、Verification Time と区別する。zero-match、multi-match、external stop、timeout、OOM、inconclusive、solver crash、infrastructure failure、unwinding assertion failure は Pass にしない。

## cost policy

cost spike と external timeout は新規45 childでは観測されなかった。solo rerun、control 比較、solver probe は実施せず、予防的 solver 変更もない。

default CaDiCaL を canonical とし、新規 child へ予防的な kissat は付けていない。slice55 でも kissat 等の solver 変更を全面的に禁止する。direct cargo/kani や direct `--solver` probe は auxiliary であり、coverage や canonical verdict には使わない。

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

mutation id は `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE55`。accepted record payload copy を empty slice へ変え、native oracle と `trailing::outcomes::p14_t10::first_accepted` selective Kani で検出を確認する。verdict、hash、diff artifact、post-revert rerun は `mutation-runs.jsonl`・`slice55-payload-copy-mutation.diff`・`slice55-mutation-native*.log.gz`・対象 Kani artifact を正本とする。

## lane ledger / evidence integrity

lane ledger は `slice55-lane-ledger.md`、機械照合結果は `slice55-lane-audit.json` にある。全 Kani lane について ledger verdict、JSONL row、raw log artifact SHA-256、exit artifact integer、OS/arch、開始/終了 HEAD を照合し、mismatch は 0 件である。未実行 lane は Pass にせず Missing/NotRun として残す。evidence は文字列置換や stale log から作らず、実 lane 実行の raw artifact と JSONL から機械抽出した。抽出スクリプトは `slice55-finalize.py`、入力は `formal-proof-runs.jsonl`、`mutation-runs.jsonl`、各 `.log.gz`/`.exit`/`.metadata.json` である。

## fixed-point / dirty-worktree measurement

Kani lane と native lane は measurement surface を commit 済み HEAD に固定して実行した。slice55 formal proof row の distinct target HEAD は ['94f0022f152e845a63f7cc458a6813f78849c2ea'] である。evidence/docs-only commit 後の final head は自分自身の log に埋め込めないため、「final HEAD で実行した」とは記録しない。measurement surface diff の確認結果は `slice55-measurement-surface.md` に記録する。mutation mutant だけは意図的な dirty-worktree measurement であり、baseline/revert/mutant を混同しない。mutation 以外で dirty measurement と記録された row: ['slice55-postrevert-p14-t10-first-accepted']。

## 環境と直列性

各 Kani lane は `KANI_JOBS=1` で実行した。全 lane を serial（KANI_JOBS=1・同時1 stream）で実行した。freeze 時の WSL precheck では他の Kani lane・手動 CBMC の稼働は観測されず、31 GiB 中 available 約30 GiB であった。本 slice の lane は serial のまま Verification Time 300 秒以内で完走した。各 artifact の `.process.jsonl.gz` に process tree、sampled RSS、external timeout の有無を残した。sampled RSS は exact peak ではない。slice55 lane の最大 sampled tree RSS は 6588140 KiB、最大 sampled CBMC RSS は 4147980 KiB だった。runner observability（内蔵 peak memory、詳細 cause classifier）は lease 外残件である。

## 残件

- K-GJ-01 全域は Required / NotRun。T=1〜T=9 の short-tail 大半と T=16〜T=18 の header-only 残り、T=20〜T=24 の second-frame 領域に残余 parent がある。T=10 系列は本 slice で完結（全件 Pass 時）、T=11 系列は slice54（PR #988、merge 済み）、T=12 系列は slice53（PR #987、merge 済み）、T=13 系列は slice52（PR #985、merge 済み）、T=19 系列は slice51（PR #984、merge 済み）、T=0 系列は slice50（PR #981、merge 済み）、T=14 系列は slice49（PR #980、merge 済み）、T=8 系列は slice48（PR #979、merge 済み）、T=15 系列は slice34 で完結済み。
- 15 parent は medium cost risk であり、300秒境界近傍または timeout が出た場合の再発リスクは actual verdict に従って残る。
- slice37 で採用済みの p12_t00 accepted kissat は solver-specific cost への既存依存であり、slice55 では変更していない。
- coverage baseline は slice54 merged coverage（659 rows・406 Pass / 253 Required-or-NotRun / 0 Fail）で再計上済み。target audit の freeze 記録は merge 済み origin/main 99865614 のものとして保持する。
- cost 支配因は未確定であり、runner の solver 入口、cause classifier、exact peak memory 計測は lease 外の整備残件である。
- docs index は Coordinator が統合時に整備する。
- 全域 Sync Commit は K-GJ-01 が全域 Pass しない限り更新しない。

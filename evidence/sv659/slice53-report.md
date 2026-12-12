# slice53 report — K-GJ-01 gateway replay proof decomposition (T=12 series completion)

生成時刻: 2026-12-11T22:00:02.403668Z

## 対象と保証範囲

slice53 では、fixed-length short-tail（`T < 16`）の13 parent `trailing::p12::t12`（n=44）から `trailing::p00::t12`（n=32）まで全13件（いずれも medium cost risk）を、既存 `short_tail_outcomes!` macro invocation の追加だけで first outcome shard へ coverage-preserving に分解した。T=12 系列（P00〜P12）の残り全件であり、分解・直接 Pass 済みの parent はない。本 slice の39 child がすべて Pass すれば T=12 系列は slice34 の T=15 系列、slice48 の T=8 系列、slice49 の T=14 系列、slice50 の T=0 系列、slice51 の T=19 header-only 系列、slice52 の T=13 系列に続く完結系列となる。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。solver attribute、solver 導入、runner solver 入口変更はない。

slice52（PR #985、T=13 系列）は merge 済みであり、本 slice はその merge head 20ae9f03 を base として lane を実行した。対象 parent は重複しない。coverage baseline は slice52 merged coverage（605行・325 Pass / 280 Required-or-NotRun / 0 Fail）をそのまま引き継ぐ。

K-GJ-01 全域、44 byte 超、cap 近傍、allocation failure、file/FS/recovery、Authorization/Recovery、製品全体保証、全域 Sync Commit はこの slice の保証範囲外である。今回の保証は固定長入力の short-tail outcome shard と selective regression に限る。

## verdict 要約

- 新規39 child: 39 Pass / 0 Fail / 0 NotRun-or-Missing。
- coverage accounting: 631 rows・364 Pass / 267 Required-or-NotRun / 0 Fail（全件 Pass 時の期待は631 rows・364 Pass / 267 Required-or-NotRun / 0 Fail）。
- mutation: killed（native detected=yes, Kani detected=yes, byte_equal=yes, post native exit=0, post Kani=passed）。
- production `journal.rs` 恒久 diff: なし。mutation 用の一時 diff だけを使い、byte-exact revert を確認対象とする。
- regression missing: 0、regression non-Pass: 0。
- lane ledger と raw log/exit artifact の機械一致 mismatch: 0。

## coverage accounting

baseline は merge 後の main coverage、すなわち slice52 coverage audit の merged coverage 605 rows・325 Pass / 280 Required-or-NotRun / 0 Fail（PR #985 取込済み）を直接使う。slice53 の対象選定と freeze は同 base 20ae9f03 で実施した。新たな historical artifact correction はない。

親13行を外し子39行を加える。actual verdict に従う merged coverage は 631 rows・364 Pass / 267 Required-or-NotRun / 0 Fail で、short-tail Required/NotRun は 188 件、header-only（T16〜T19 fixed-length parent）Required/NotRun は 20 件である。親/子/diagnostic run、solo rerun、control、solver probe、mutation run、pipeline smoke run（`slice53-smoke-p00-t12-first-bad-checksum`）は coverage に二重計上しない。

## Kani lane

| lane | receipt | verdict | exit | matched | Verification Time | shell wall | cause |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| new p12_t12 first_bad_checksum | `slice53-p12-t12-first-bad-checksum` | Pass | 0 | 1 | 36.57154s | 90.621709s | - |
| new p12_t12 first_sequence_gap | `slice53-p12-t12-first-sequence-gap` | Pass | 0 | 1 | 37.085205s | 192.506823s | - |
| new p12_t12 first_accepted | `slice53-p12-t12-first-accepted` | Pass | 0 | 1 | 122.620316s | 187.437554s | - |
| new p11_t12 first_bad_checksum | `slice53-p11-t12-first-bad-checksum` | Pass | 0 | 1 | 68.09623s | 208.19543s | - |
| new p11_t12 first_sequence_gap | `slice53-p11-t12-first-sequence-gap` | Pass | 0 | 1 | 43.011932s | 105.592962s | - |
| new p11_t12 first_accepted | `slice53-p11-t12-first-accepted` | Pass | 0 | 1 | 84.66109s | 142.282261s | - |
| new p10_t12 first_bad_checksum | `slice53-p10-t12-first-bad-checksum` | Pass | 0 | 1 | 33.41306s | 85.969007s | - |
| new p10_t12 first_sequence_gap | `slice53-p10-t12-first-sequence-gap` | Pass | 0 | 1 | 32.914734s | 83.584024s | - |
| new p10_t12 first_accepted | `slice53-p10-t12-first-accepted` | Pass | 0 | 1 | 90.56876s | 155.511113s | - |
| new p09_t12 first_bad_checksum | `slice53-p09-t12-first-bad-checksum` | Pass | 0 | 1 | 29.975643s | 82.034081s | - |
| new p09_t12 first_sequence_gap | `slice53-p09-t12-first-sequence-gap` | Pass | 0 | 1 | 32.490314s | 84.946106s | - |
| new p09_t12 first_accepted | `slice53-p09-t12-first-accepted` | Pass | 0 | 1 | 77.82863s | 134.18246s | - |
| new p08_t12 first_bad_checksum | `slice53-p08-t12-first-bad-checksum` | Pass | 0 | 1 | 66.22517s | 122.6959s | - |
| new p08_t12 first_sequence_gap | `slice53-p08-t12-first-sequence-gap` | Pass | 0 | 1 | 32.599483s | 137.420282s | - |
| new p08_t12 first_accepted | `slice53-p08-t12-first-accepted` | Pass | 0 | 1 | 77.1039s | 133.872909s | - |
| new p07_t12 first_bad_checksum | `slice53-p07-t12-first-bad-checksum` | Pass | 0 | 1 | 31.787357s | 83.769678s | - |
| new p07_t12 first_sequence_gap | `slice53-p07-t12-first-sequence-gap` | Pass | 0 | 1 | 73.08221s | 178.488955s | - |
| new p07_t12 first_accepted | `slice53-p07-t12-first-accepted` | Pass | 0 | 1 | 72.88358s | 130.706343s | - |
| new p06_t12 first_bad_checksum | `slice53-p06-t12-first-bad-checksum` | Pass | 0 | 1 | 30.585682s | 90.882154s | - |
| new p06_t12 first_sequence_gap | `slice53-p06-t12-first-sequence-gap` | Pass | 0 | 1 | 29.633541s | 81.922307s | - |
| new p06_t12 first_accepted | `slice53-p06-t12-first-accepted` | Pass | 0 | 1 | 70.72362s | 126.71604s | - |
| new p05_t12 first_bad_checksum | `slice53-p05-t12-first-bad-checksum` | Pass | 0 | 1 | 46.296486s | 113.281993s | - |
| new p05_t12 first_sequence_gap | `slice53-p05-t12-first-sequence-gap` | Pass | 0 | 1 | 28.539198s | 101.419261s | - |
| new p05_t12 first_accepted | `slice53-p05-t12-first-accepted` | Pass | 0 | 1 | 64.715s | 123.224514s | - |
| new p04_t12 first_bad_checksum | `slice53-p04-t12-first-bad-checksum` | Pass | 0 | 1 | 25.999443s | 77.441155s | - |
| new p04_t12 first_sequence_gap | `slice53-p04-t12-first-sequence-gap` | Pass | 0 | 1 | 25.225225s | 75.727845s | - |
| new p04_t12 first_accepted | `slice53-p04-t12-first-accepted` | Pass | 0 | 1 | 55.594692s | 108.5245s | - |
| new p03_t12 first_bad_checksum | `slice53-p03-t12-first-bad-checksum` | Pass | 0 | 1 | 25.808575s | 76.91236s | - |
| new p03_t12 first_sequence_gap | `slice53-p03-t12-first-sequence-gap` | Pass | 0 | 1 | 25.706953s | 76.485448s | - |
| new p03_t12 first_accepted | `slice53-p03-t12-first-accepted` | Pass | 0 | 1 | 57.89105s | 112.100234s | - |
| new p02_t12 first_bad_checksum | `slice53-p02-t12-first-bad-checksum` | Pass | 0 | 1 | 23.060778s | 73.778601s | - |
| new p02_t12 first_sequence_gap | `slice53-p02-t12-first-sequence-gap` | Pass | 0 | 1 | 23.483027s | 73.205179s | - |
| new p02_t12 first_accepted | `slice53-p02-t12-first-accepted` | Pass | 0 | 1 | 61.71961s | 115.675115s | - |
| new p01_t12 first_bad_checksum | `slice53-p01-t12-first-bad-checksum` | Pass | 0 | 1 | 24.173458s | 74.705981s | - |
| new p01_t12 first_sequence_gap | `slice53-p01-t12-first-sequence-gap` | Pass | 0 | 1 | 24.249323s | 74.998446s | - |
| new p01_t12 first_accepted | `slice53-p01-t12-first-accepted` | Pass | 0 | 1 | 50.474136s | 103.333188s | - |
| new p00_t12 first_bad_checksum | `slice53-p00-t12-first-bad-checksum` | Pass | 0 | 1 | 21.590485s | 54.853377s | - |
| new p00_t12 first_sequence_gap | `slice53-p00-t12-first-sequence-gap` | Pass | 0 | 1 | 22.476992s | 73.251316s | - |
| new p00_t12 first_accepted | `slice53-p00-t12-first-accepted` | Pass | 0 | 1 | 23.007992s | 72.365416s | - |
| len00 single regression | `slice53-exact-len00-single` | Pass | 0 | 1 | 0.708311s | 52.334923s | - |
| len01 single regression | `slice53-exact-len01-single` | Pass | 0 | 1 | 0.82454s | 115.406366s | - |
| bad header regression | `slice53-bad-header` | Pass | 0 | 1 | 10.839771s | 61.614776s | - |
| incomplete first regression | `slice53-incomplete-first` | Pass | 0 | 1 | 10.866468s | 60.924296s | - |
| K-GJ-02 regression | `slice53-kgj02` | Pass | 0 | 1 | 76.47554s | 146.653677s | - |
| K-GJ-03 regression | `slice53-kgj03` | Pass | 0 | 1 | 35.47141s | 116.647579s | - |
| class outcome regression | `slice53-class-p00-bad-checksum` | Pass | 0 | 1 | 25.162281s | 75.933669s | - |
| p11 accepted representative | `slice53-regression-p11-t00-first-accepted` | Pass | 0 | 1 | 80.64361s | 137.999085s | - |
| p05 accepted representative | `slice53-regression-p05-t08-first-accepted` | Pass | 0 | 1 | 61.76695s | 116.256327s | - |
| p08 accepted representative | `slice53-regression-p08-t14-first-accepted` | Pass | 0 | 1 | 76.00353s | 132.33406s | - |
| p12 bad checksum solver-boundary regression | `slice53-regression-p12-t00-first-bad-checksum` | Pass | 0 | 1 | 34.062454s | 85.964122s | - |
| p12 sequence gap solver-boundary regression | `slice53-regression-p12-t00-first-sequence-gap` | Pass | 0 | 1 | 34.75796s | 86.964771s | - |
| p12 accepted solver-boundary regression | `slice53-regression-p12-t00-first-accepted` | Pass | 0 | 1 | 148.16145s | 272.324913s | - |
| slice20 representative (p20_t04 first_bad_checksum) | `slice53-slice20-representative` | Pass | 0 | 1 | 42.145344s | 95.760777s | - |
| slice21 representative (p00_t16 accepted_declared_length) | `slice53-slice21-representative` | Pass | 0 | 1 | 49.318325s | 103.97317s | - |
| slice22 representative (p01_t17 accepted_bad_version) | `slice53-slice22-representative` | Pass | 0 | 1 | 80.57672s | 136.889406s | - |
| slice23 representative (p05_t07 first_sequence_gap) | `slice53-slice23-representative` | Pass | 0 | 1 | 28.589272s | 79.489229s | - |
| slice24 representative (p01_t00 first_bad_checksum) | `slice53-slice24-representative` | Pass | 0 | 1 | 54.12875s | 109.648869s | - |
| slice25 representative (p02_t00 first_accepted) | `slice53-slice25-representative` | Pass | 0 | 1 | 105.921135s | 249.702889s | - |
| slice26 representative (class payload24 accepted) | `slice53-slice26-representative` | Pass | 0 | 1 | 185.02248s | 338.059305s | - |
| slice27 representative (p03_t00 first_accepted) | `slice53-slice27-representative` | Pass | 0 | 1 | 113.12977s | 193.506839s | - |
| slice28 representative (p04_t00 first_bad_checksum) | `slice53-slice28-representative` | Pass | 0 | 1 | 30.784111s | 114.281598s | - |
| slice29 representative (p05_t00 first_bad_checksum) | `slice53-slice29-representative` | Pass | 0 | 1 | 37.18098s | 126.181188s | - |
| slice30 representative (p06_t00 first_bad_checksum) | `slice53-slice30-representative` | Pass | 0 | 1 | 42.92941s | 131.371904s | - |
| slice31 representative (p07_t00 first_bad_checksum) | `slice53-slice31-representative` | Pass | 0 | 1 | 35.886314s | 153.211826s | - |
| slice32 representative (p08_t00 first_bad_checksum) | `slice53-slice32-representative` | Pass | 0 | 1 | 39.734837s | 165.535075s | - |
| slice33 representative (p09_t00 first_bad_checksum) | `slice53-slice33-representative` | Pass | 0 | 1 | 62.74564s | 167.981791s | - |
| slice34 representative (p10_t00 first_bad_checksum) | `slice53-slice34-representative` | Pass | 0 | 1 | 82.10439s | 183.581624s | - |
| slice35 representative (p11_t00 first_bad_checksum) | `slice53-slice35-representative` | Pass | 0 | 1 | 50.288345s | 158.097194s | - |
| slice36 representative (p12_t00 first_bad_checksum) | `slice53-slice36-representative` | Pass | 0 | 1 | 96.67392s | 168.461456s | - |
| slice37 representative (p12_t00 first_accepted) | `slice53-slice37-representative` | Pass | 0 | 1 | 263.09717s | 323.230485s | - |
| slice38 representative (p13_t00 first_bad_checksum) | `slice53-slice38-representative` | Pass | 0 | 1 | 105.82729s | 215.00597s | - |
| slice39 representative (p14_t00 first_bad_checksum) | `slice53-slice39-representative` | Pass | 0 | 1 | 81.26085s | 284.477016s | - |
| slice47 representative (p15_t00 first_bad_checksum) | `slice53-slice47-representative` | Pass | 0 | 1 | 78.31546s | 223.060752s | - |
| slice48 representative (p01_t08 first_bad_checksum) | `slice53-slice48-representative` | Pass | 0 | 1 | 26.11383s | 81.229525s | - |
| slice49 representative (p04_t14 first_bad_checksum) | `slice53-slice49-representative` | Pass | 0 | 1 | 26.950583s | 79.808398s | - |
| slice50 representative (p22_t00 first_accepted) | `slice53-slice50-representative` | Pass | 0 | 1 | 105.275696s | 152.724156s | - |
| slice51 representative (p03_t19 accepted_declared_length) | `slice53-slice51-representative` | Pass | 0 | 1 | 137.39589s | 204.149681s | - |
| slice52 representative (p11_t13 first_accepted) | `slice53-slice52-representative` | Pass | 0 | 1 | 80.381256s | 152.907696s | - |

pass 判定は exit 0、runner verdict pass、harnesses_matched=1、failed checks 0、raw log の `VERIFICATION:- SUCCESSFUL`、Verification Time 300秒以内をすべて満たす場合だけである。shell wall には compile/loading を含むため、Verification Time と区別する。zero-match、multi-match、external stop、timeout、OOM、inconclusive、solver crash、infrastructure failure、unwinding assertion failure は Pass にしない。

## cost policy

cost spike と external timeout は新規39 childでは観測されなかった。solo rerun、control 比較、solver probe は実施せず、予防的 solver 変更もない。

default CaDiCaL を canonical とし、新規 child へ予防的な kissat は付けていない。slice53 でも kissat 等の solver 変更を全面的に禁止する。direct cargo/kani や direct `--solver` probe は auxiliary であり、coverage や canonical verdict には使わない。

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

mutation id は `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE53`。accepted record payload copy を empty slice へ変え、native oracle と `trailing::outcomes::p12_t12::first_accepted` selective Kani で検出を確認する。verdict、hash、diff artifact、post-revert rerun は `mutation-runs.jsonl`・`slice53-payload-copy-mutation.diff`・`slice53-mutation-native*.log.gz`・対象 Kani artifact を正本とする。

## lane ledger / evidence integrity

lane ledger は `slice53-lane-ledger.md`、機械照合結果は `slice53-lane-audit.json` にある。全 Kani lane について ledger verdict、JSONL row、raw log artifact SHA-256、exit artifact integer、OS/arch、開始/終了 HEAD を照合し、mismatch は 0 件である。未実行 lane は Pass にせず Missing/NotRun として残す。evidence は文字列置換や stale log から作らず、実 lane 実行の raw artifact と JSONL から機械抽出した。抽出スクリプトは `slice53-finalize.py`、入力は `formal-proof-runs.jsonl`、`mutation-runs.jsonl`、各 `.log.gz`/`.exit`/`.metadata.json` である。

## fixed-point / dirty-worktree measurement

Kani lane と native lane は measurement surface を commit 済み HEAD に固定して実行した。slice53 formal proof row の distinct target HEAD は ['afbc841b7ee5e4eb0197c056920ce6a1cc07892b'] である。evidence/docs-only commit 後の final head は自分自身の log に埋め込めないため、「final HEAD で実行した」とは記録しない。measurement surface diff の確認結果は `slice53-measurement-surface.md` に記録する。mutation mutant だけは意図的な dirty-worktree measurement であり、baseline/revert/mutant を混同しない。mutation 以外で dirty measurement と記録された row: ['slice53-postrevert-p12-t12-first-accepted']。

## 環境と直列性

各 Kani lane は `KANI_JOBS=1` で実行した。全 lane を serial（KANI_JOBS=1・同時1 stream）で実行した。freeze 時の WSL precheck では audio-lens 側の別 Kani lane（al-media、unwind=16）が稼働していたが、16 cores・available memory 約29 GiB であり、本 slice の lane は serial のまま Verification Time 300 秒以内で完走した。各 artifact の `.process.jsonl.gz` に process tree、sampled RSS、external timeout の有無を残した。sampled RSS は exact peak ではない。slice53 lane の最大 sampled tree RSS は 6886392 KiB、最大 sampled CBMC RSS は 4170324 KiB だった。runner observability（内蔵 peak memory、詳細 cause classifier）は lease 外残件である。

## 残件

- K-GJ-01 全域は Required / NotRun。T=1〜T=11・T=14 未満側の short-tail 大半と T=16〜T=18 の header-only 残り、T=20〜T=24 の second-frame 領域に残余 parent がある。T=12 系列は本 slice で完結（全件 Pass 時）、T=13 系列は slice52（PR #985、merge 済み）、T=19 系列は slice51（PR #984、merge 済み）、T=0 系列は slice50（PR #981、merge 済み）、T=14 系列は slice49（PR #980、merge 済み）、T=8 系列は slice48（PR #979、merge 済み）、T=15 系列は slice34 で完結済み。
- 13 parent は medium cost risk であり、300秒境界近傍または timeout が出た場合の再発リスクは actual verdict に従って残る。
- slice37 で採用済みの p12_t00 accepted kissat は solver-specific cost への既存依存であり、slice53 では変更していない。
- coverage baseline は merge 後の slice52 merged coverage（605 rows・325 Pass / 280 Required-or-NotRun / 0 Fail）で再計上済み。target audit の freeze 記録は同 base 20ae9f03 のものとして保持する。
- cost 支配因は未確定であり、runner の solver 入口、cause classifier、exact peak memory 計測は lease 外の整備残件である。
- docs index は Coordinator が統合時に整備する。
- 全域 Sync Commit は K-GJ-01 が全域 Pass しない限り更新しない。

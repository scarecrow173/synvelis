# slice54 report — K-GJ-01 gateway replay proof decomposition (T=11 series completion)

生成時刻: 2026-12-12T03:15:05.685478Z

## 対象と保証範囲

slice54 では、fixed-length short-tail（`T < 16`）の14 parent `trailing::p13::t11`（n=44）から `trailing::p00::t11`（n=31）まで全14件（いずれも medium cost risk）を、既存 `short_tail_outcomes!` macro invocation の追加だけで first outcome shard へ coverage-preserving に分解した。T=11 系列（P00〜P13）の残り全件であり、分解・直接 Pass 済みの parent はない。本 slice の42 child がすべて Pass すれば T=11 系列は slice34 の T=15 系列、slice48 の T=8 系列、slice49 の T=14 系列、slice50 の T=0 系列、slice51 の T=19 header-only 系列、slice52 の T=13 系列、slice53 の T=12 系列に続く完結系列となる。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。solver attribute、solver 導入、runner solver 入口変更はない。

slice53（PR #987、T=12 系列）は merge pending であり、本 slice はその PR head f10f2ebf を stacked base として lane を実行した。対象 parent は重複しない。coverage baseline は slice53 coverage audit の merged coverage（631行・364 Pass / 267 Required-or-NotRun / 0 Fail、PR #987 時点）をそのまま引き継ぐ。

K-GJ-01 全域、44 byte 超、cap 近傍、allocation failure、file/FS/recovery、Authorization/Recovery、製品全体保証、全域 Sync Commit はこの slice の保証範囲外である。今回の保証は固定長入力の short-tail outcome shard と selective regression に限る。

## verdict 要約

- 新規42 child: 42 Pass / 0 Fail / 0 NotRun-or-Missing。
- coverage accounting: 659 rows・406 Pass / 253 Required-or-NotRun / 0 Fail（全件 Pass 時の期待は659 rows・406 Pass / 253 Required-or-NotRun / 0 Fail）。
- mutation: killed（native detected=yes, Kani detected=yes, byte_equal=yes, post native exit=0, post Kani=passed）。
- production `journal.rs` 恒久 diff: なし。mutation 用の一時 diff だけを使い、byte-exact revert を確認対象とする。
- regression missing: 0、regression non-Pass: 0。
- lane ledger と raw log/exit artifact の機械一致 mismatch: 0。

## coverage accounting

baseline は slice53 coverage audit の merged coverage 631 rows・364 Pass / 267 Required-or-NotRun / 0 Fail（PR #987 時点）を直接使う。slice54 の対象選定と freeze は stacked base f10f2ebf で実施した。新たな historical artifact correction はない。

親14行を外し子42行を加える。actual verdict に従う merged coverage は 659 rows・406 Pass / 253 Required-or-NotRun / 0 Fail で、short-tail Required/NotRun は 174 件、header-only（T16〜T19 fixed-length parent）Required/NotRun は 20 件である。親/子/diagnostic run、solo rerun、control、solver probe、mutation run は coverage に二重計上しない。

## Kani lane

| lane | receipt | verdict | exit | matched | Verification Time | shell wall | cause |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| new p13_t11 first_bad_checksum | `slice54-p13-t11-first-bad-checksum` | Pass | 0 | 1 | 35.718956s | 71.424519s | - |
| new p13_t11 first_sequence_gap | `slice54-p13-t11-first-sequence-gap` | Pass | 0 | 1 | 34.65464s | 87.27035s | - |
| new p13_t11 first_accepted | `slice54-p13-t11-first-accepted` | Pass | 0 | 1 | 83.21076s | 141.762372s | - |
| new p12_t11 first_bad_checksum | `slice54-p12-t11-first-bad-checksum` | Pass | 0 | 1 | 32.977463s | 85.575926s | - |
| new p12_t11 first_sequence_gap | `slice54-p12-t11-first-sequence-gap` | Pass | 0 | 1 | 34.201607s | 86.75302s | - |
| new p12_t11 first_accepted | `slice54-p12-t11-first-accepted` | Pass | 0 | 1 | 82.45734s | 141.068991s | - |
| new p11_t11 first_bad_checksum | `slice54-p11-t11-first-bad-checksum` | Pass | 0 | 1 | 33.032124s | 85.635458s | - |
| new p11_t11 first_sequence_gap | `slice54-p11-t11-first-sequence-gap` | Pass | 0 | 1 | 33.787086s | 86.172631s | - |
| new p11_t11 first_accepted | `slice54-p11-t11-first-accepted` | Pass | 0 | 1 | 87.41056s | 146.275308s | - |
| new p10_t11 first_bad_checksum | `slice54-p10-t11-first-bad-checksum` | Pass | 0 | 1 | 31.93581s | 85.050818s | - |
| new p10_t11 first_sequence_gap | `slice54-p10-t11-first-sequence-gap` | Pass | 0 | 1 | 32.266056s | 85.396356s | - |
| new p10_t11 first_accepted | `slice54-p10-t11-first-accepted` | Pass | 0 | 1 | 77.09459s | 134.717197s | - |
| new p09_t11 first_bad_checksum | `slice54-p09-t11-first-bad-checksum` | Pass | 0 | 1 | 30.779585s | 84.023224s | - |
| new p09_t11 first_sequence_gap | `slice54-p09-t11-first-sequence-gap` | Pass | 0 | 1 | 31.321733s | 84.141441s | - |
| new p09_t11 first_accepted | `slice54-p09-t11-first-accepted` | Pass | 0 | 1 | 92.721695s | 160.234431s | - |
| new p08_t11 first_bad_checksum | `slice54-p08-t11-first-bad-checksum` | Pass | 0 | 1 | 30.440813s | 84.041808s | - |
| new p08_t11 first_sequence_gap | `slice54-p08-t11-first-sequence-gap` | Pass | 0 | 1 | 36.841335s | 90.535983s | - |
| new p08_t11 first_accepted | `slice54-p08-t11-first-accepted` | Pass | 0 | 1 | 66.309006s | 127.116917s | - |
| new p07_t11 first_bad_checksum | `slice54-p07-t11-first-bad-checksum` | Pass | 0 | 1 | 29.374002s | 82.063816s | - |
| new p07_t11 first_sequence_gap | `slice54-p07-t11-first-sequence-gap` | Pass | 0 | 1 | 29.67736s | 82.097987s | - |
| new p07_t11 first_accepted | `slice54-p07-t11-first-accepted` | Pass | 0 | 1 | 62.101624s | 118.006424s | - |
| new p06_t11 first_bad_checksum | `slice54-p06-t11-first-bad-checksum` | Pass | 0 | 1 | 27.759434s | 79.996002s | - |
| new p06_t11 first_sequence_gap | `slice54-p06-t11-first-sequence-gap` | Pass | 0 | 1 | 27.56821s | 79.663812s | - |
| new p06_t11 first_accepted | `slice54-p06-t11-first-accepted` | Pass | 0 | 1 | 65.25267s | 121.543555s | - |
| new p05_t11 first_bad_checksum | `slice54-p05-t11-first-bad-checksum` | Pass | 0 | 1 | 28.033148s | 83.620912s | - |
| new p05_t11 first_sequence_gap | `slice54-p05-t11-first-sequence-gap` | Pass | 0 | 1 | 27.350294s | 79.055574s | - |
| new p05_t11 first_accepted | `slice54-p05-t11-first-accepted` | Pass | 0 | 1 | 80.54816s | 185.589018s | - |
| new p04_t11 first_bad_checksum | `slice54-p04-t11-first-bad-checksum` | Pass | 0 | 1 | 27.916763s | 81.607354s | - |
| new p04_t11 first_sequence_gap | `slice54-p04-t11-first-sequence-gap` | Pass | 0 | 1 | 27.514101s | 79.954103s | - |
| new p04_t11 first_accepted | `slice54-p04-t11-first-accepted` | Pass | 0 | 1 | 61.64936s | 118.091917s | - |
| new p03_t11 first_bad_checksum | `slice54-p03-t11-first-bad-checksum` | Pass | 0 | 1 | 25.9599s | 78.673335s | - |
| new p03_t11 first_sequence_gap | `slice54-p03-t11-first-sequence-gap` | Pass | 0 | 1 | 26.166258s | 77.884808s | - |
| new p03_t11 first_accepted | `slice54-p03-t11-first-accepted` | Pass | 0 | 1 | 58.404507s | 114.818399s | - |
| new p02_t11 first_bad_checksum | `slice54-p02-t11-first-bad-checksum` | Pass | 0 | 1 | 25.077053s | 77.889021s | - |
| new p02_t11 first_sequence_gap | `slice54-p02-t11-first-sequence-gap` | Pass | 0 | 1 | 25.183365s | 92.428483s | - |
| new p02_t11 first_accepted | `slice54-p02-t11-first-accepted` | Pass | 0 | 1 | 54.644543s | 110.45157s | - |
| new p01_t11 first_bad_checksum | `slice54-p01-t11-first-bad-checksum` | Pass | 0 | 1 | 26.002945s | 78.453499s | - |
| new p01_t11 first_sequence_gap | `slice54-p01-t11-first-sequence-gap` | Pass | 0 | 1 | 29.051924s | 86.388887s | - |
| new p01_t11 first_accepted | `slice54-p01-t11-first-accepted` | Pass | 0 | 1 | 46.10887s | 105.499622s | - |
| new p00_t11 first_bad_checksum | `slice54-p00-t11-first-bad-checksum` | Pass | 0 | 1 | 21.29793s | 72.908629s | - |
| new p00_t11 first_sequence_gap | `slice54-p00-t11-first-sequence-gap` | Pass | 0 | 1 | 21.802973s | 74.033281s | - |
| new p00_t11 first_accepted | `slice54-p00-t11-first-accepted` | Pass | 0 | 1 | 22.483192s | 73.769673s | - |
| len00 single regression | `slice54-exact-len00-single` | Pass | 0 | 1 | 0.473438s | 92.141144s | - |
| len01 single regression | `slice54-exact-len01-single` | Pass | 0 | 1 | 0.479643s | 104.479938s | - |
| bad header regression | `slice54-bad-header` | Pass | 0 | 1 | 10.363777s | 60.756281s | - |
| incomplete first regression | `slice54-incomplete-first` | Pass | 0 | 1 | 10.63208s | 60.517672s | - |
| K-GJ-02 regression | `slice54-kgj02` | Pass | 0 | 1 | 35.154896s | 88.240165s | - |
| K-GJ-03 regression | `slice54-kgj03` | Pass | 0 | 1 | 24.361387s | 76.417873s | - |
| class outcome regression | `slice54-class-p00-bad-checksum` | Pass | 0 | 1 | 24.296934s | 76.552128s | - |
| p11 accepted representative | `slice54-regression-p11-t00-first-accepted` | Pass | 0 | 1 | 77.0974s | 134.768869s | - |
| p05 accepted representative | `slice54-regression-p05-t08-first-accepted` | Pass | 0 | 1 | 60.819035s | 117.732094s | - |
| p08 accepted representative | `slice54-regression-p08-t14-first-accepted` | Pass | 0 | 1 | 73.52429s | 134.758919s | - |
| p12 bad checksum solver-boundary regression | `slice54-regression-p12-t00-first-bad-checksum` | Pass | 0 | 1 | 37.468334s | 110.788826s | - |
| p12 sequence gap solver-boundary regression | `slice54-regression-p12-t00-first-sequence-gap` | Pass | 0 | 1 | 37.58873s | 92.275011s | - |
| p12 accepted solver-boundary regression | `slice54-regression-p12-t00-first-accepted` | Pass | 0 | 1 | 89.81792s | 159.245149s | - |
| slice20 representative (p20_t04 first_bad_checksum) | `slice54-slice20-representative` | Pass | 0 | 1 | 51.829903s | 251.264309s | - |
| slice21 representative (p00_t16 accepted_declared_length) | `slice54-slice21-representative` | Pass | 0 | 1 | 43.323467s | 97.538733s | - |
| slice22 representative (p01_t17 accepted_bad_version) | `slice54-slice22-representative` | Pass | 0 | 1 | 76.14978s | 133.293882s | - |
| slice23 representative (p05_t07 first_sequence_gap) | `slice54-slice23-representative` | Pass | 0 | 1 | 103.60951s | 182.485644s | - |
| slice24 representative (p01_t00 first_bad_checksum) | `slice54-slice24-representative` | Pass | 0 | 1 | 28.536173s | 103.536001s | - |
| slice25 representative (p02_t00 first_accepted) | `slice54-slice25-representative` | Pass | 0 | 1 | 117.533775s | 187.849789s | - |
| slice26 representative (class payload24 accepted) | `slice54-slice26-representative` | Pass | 0 | 1 | 167.97876s | 246.631671s | - |
| slice27 representative (p03_t00 first_accepted) | `slice54-slice27-representative` | Pass | 0 | 1 | 73.841286s | 141.349309s | - |
| slice28 representative (p04_t00 first_bad_checksum) | `slice54-slice28-representative` | Pass | 0 | 1 | 28.525295s | 83.898231s | - |
| slice29 representative (p05_t00 first_bad_checksum) | `slice54-slice29-representative` | Pass | 0 | 1 | 29.543013s | 85.615886s | - |
| slice30 representative (p06_t00 first_bad_checksum) | `slice54-slice30-representative` | Pass | 0 | 1 | 37.122044s | 100.325605s | - |
| slice31 representative (p07_t00 first_bad_checksum) | `slice54-slice31-representative` | Pass | 0 | 1 | 66.33695s | 182.490286s | - |
| slice32 representative (p08_t00 first_bad_checksum) | `slice54-slice32-representative` | Pass | 0 | 1 | 35.089844s | 116.518081s | - |
| slice33 representative (p09_t00 first_bad_checksum) | `slice54-slice33-representative` | Pass | 0 | 1 | 36.19046s | 98.28821s | - |
| slice34 representative (p10_t00 first_bad_checksum) | `slice54-slice34-representative` | Pass | 0 | 1 | 35.888485s | 95.340809s | - |
| slice35 representative (p11_t00 first_bad_checksum) | `slice54-slice35-representative` | Pass | 0 | 1 | 37.06396s | 98.262895s | - |
| slice36 representative (p12_t00 first_bad_checksum) | `slice54-slice36-representative` | Pass | 0 | 1 | 34.261543s | 70.168499s | - |
| slice37 representative (p12_t00 first_accepted) | `slice54-slice37-representative` | Pass | 0 | 1 | 76.96308s | 145.567819s | - |
| slice38 representative (p13_t00 first_bad_checksum) | `slice54-slice38-representative` | Pass | 0 | 1 | 37.083904s | 92.405319s | - |
| slice39 representative (p14_t00 first_bad_checksum) | `slice54-slice39-representative` | Pass | 0 | 1 | 36.215485s | 90.288281s | - |
| slice47 representative (p15_t00 first_bad_checksum) | `slice54-slice47-representative` | Pass | 0 | 1 | 37.540432s | 91.432646s | - |
| slice48 representative (p01_t08 first_bad_checksum) | `slice54-slice48-representative` | Pass | 0 | 1 | 24.574135s | 77.119115s | - |
| slice49 representative (p04_t14 first_bad_checksum) | `slice54-slice49-representative` | Pass | 0 | 1 | 31.277494s | 86.20545s | - |
| slice50 representative (p22_t00 first_accepted) | `slice54-slice50-representative` | Pass | 0 | 1 | 109.492805s | 210.939227s | - |
| slice51 representative (p03_t19 accepted_declared_length) | `slice54-slice51-representative` | Pass | 0 | 1 | 131.21237s | 190.686516s | - |
| slice52 representative (p11_t13 first_accepted) | `slice54-slice52-representative` | Pass | 0 | 1 | 98.496254s | 158.7843s | - |
| slice53 representative (p12_t12 first_accepted) | `slice54-slice53-representative` | Pass | 0 | 1 | 92.8088s | 161.773685s | - |

pass 判定は exit 0、runner verdict pass、harnesses_matched=1、failed checks 0、raw log の `VERIFICATION:- SUCCESSFUL`、Verification Time 300秒以内をすべて満たす場合だけである。shell wall には compile/loading を含むため、Verification Time と区別する。zero-match、multi-match、external stop、timeout、OOM、inconclusive、solver crash、infrastructure failure、unwinding assertion failure は Pass にしない。

## cost policy

cost spike と external timeout は新規42 childでは観測されなかった。solo rerun、control 比較、solver probe は実施せず、予防的 solver 変更もない。

default CaDiCaL を canonical とし、新規 child へ予防的な kissat は付けていない。slice54 でも kissat 等の solver 変更を全面的に禁止する。direct cargo/kani や direct `--solver` probe は auxiliary であり、coverage や canonical verdict には使わない。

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

mutation id は `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE54`。accepted record payload copy を empty slice へ変え、native oracle と `trailing::outcomes::p13_t11::first_accepted` selective Kani で検出を確認する。verdict、hash、diff artifact、post-revert rerun は `mutation-runs.jsonl`・`slice54-payload-copy-mutation.diff`・`slice54-mutation-native*.log.gz`・対象 Kani artifact を正本とする。

## lane ledger / evidence integrity

lane ledger は `slice54-lane-ledger.md`、機械照合結果は `slice54-lane-audit.json` にある。全 Kani lane について ledger verdict、JSONL row、raw log artifact SHA-256、exit artifact integer、OS/arch、開始/終了 HEAD を照合し、mismatch は 0 件である。未実行 lane は Pass にせず Missing/NotRun として残す。evidence は文字列置換や stale log から作らず、実 lane 実行の raw artifact と JSONL から機械抽出した。抽出スクリプトは `slice54-finalize.py`、入力は `formal-proof-runs.jsonl`、`mutation-runs.jsonl`、各 `.log.gz`/`.exit`/`.metadata.json` である。

## fixed-point / dirty-worktree measurement

Kani lane と native lane は measurement surface を commit 済み HEAD に固定して実行した。slice54 formal proof row の distinct target HEAD は ['d7b2fe4c378f0d308ce7719030c2c8361f29189c'] である。evidence/docs-only commit 後の final head は自分自身の log に埋め込めないため、「final HEAD で実行した」とは記録しない。measurement surface diff の確認結果は `slice54-measurement-surface.md` に記録する。mutation mutant だけは意図的な dirty-worktree measurement であり、baseline/revert/mutant を混同しない。mutation 以外で dirty measurement と記録された row: ['slice54-postrevert-p13-t11-first-accepted']。

## 環境と直列性

各 Kani lane は `KANI_JOBS=1` で実行した。全 lane を serial（KANI_JOBS=1・同時1 stream）で実行した。freeze 時の WSL precheck では audio-lens 側の別 Kani lane（al-media、unwind=16）が稼働していたが、16 cores・available memory 約29 GiB であり、本 slice の lane は serial のまま Verification Time 300 秒以内で完走した。各 artifact の `.process.jsonl.gz` に process tree、sampled RSS、external timeout の有無を残した。sampled RSS は exact peak ではない。slice54 lane の最大 sampled tree RSS は 6179232 KiB、最大 sampled CBMC RSS は 4138108 KiB だった。runner observability（内蔵 peak memory、詳細 cause classifier）は lease 外残件である。

## 残件

- K-GJ-01 全域は Required / NotRun。T=1〜T=10 の short-tail 大半と T=16〜T=18 の header-only 残り、T=20〜T=24 の second-frame 領域に残余 parent がある。T=11 系列は本 slice で完結（全件 Pass 時）、T=12 系列は slice53（PR #987、merge pending）、T=13 系列は slice52（PR #985、merge 済み）、T=19 系列は slice51（PR #984、merge 済み）、T=0 系列は slice50（PR #981、merge 済み）、T=14 系列は slice49（PR #980、merge 済み）、T=8 系列は slice48（PR #979、merge 済み）、T=15 系列は slice34 で完結済み。
- 14 parent は medium cost risk であり、300秒境界近傍または timeout が出た場合の再発リスクは actual verdict に従って残る。
- slice37 で採用済みの p12_t00 accepted kissat は solver-specific cost への既存依存であり、slice54 では変更していない。
- coverage baseline は slice53 merged coverage（631 rows・364 Pass / 267 Required-or-NotRun / 0 Fail）で再計上済み。target audit の freeze 記録は stacked base f10f2ebf のものとして保持する。
- cost 支配因は未確定であり、runner の solver 入口、cause classifier、exact peak memory 計測は lease 外の整備残件である。
- docs index は Coordinator が統合時に整備する。
- 全域 Sync Commit は K-GJ-01 が全域 Pass しない限り更新しない。

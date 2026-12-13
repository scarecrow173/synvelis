# slice58 report — K-GJ-01 gateway replay proof decomposition (T=6 series completion)

生成時刻: 2026-12-13T11:11:46.109868Z

## 対象と保証範囲

slice58 では、fixed-length short-tail（`T < 16`）の残り19 parent `trailing::p18::t06`（n=44）から `trailing::p00::t06`（n=26）まで全19件（いずれも medium cost risk）を、既存 `short_tail_outcomes!` macro invocation の追加だけで first outcome shard へ coverage-preserving に分解した。T=6 系列（P00〜P18）の残り全件であり、分解・直接 Pass 済みの parent はない。本 slice の57 child がすべて Pass すれば T=6 系列は slice34 の T=15 系列、slice48 の T=8 系列、slice49 の T=14 系列、slice50 の T=0 系列、slice51 の T=19 header-only 系列、slice52 の T=13 系列、slice53 の T=12 系列、slice54 の T=11 系列、slice55 の T=10 系列、slice56 の T=9 系列、slice57 の T=7 系列に続く完結系列となる。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。solver attribute、solver 導入、runner solver 入口変更はない。

slice57（PR #991、T=7 系列）は merge 済みであり、本 slice は merge 後の origin/main d5725f2d（PR #1009 merge。PR #999/#1002/#1005/#1006 の ruviform pin 更新と feature merge を含む）を直接 base として lane を再実行した。第1回 lane は base 6d57971f で全 Pass したが、lane 実行中の origin/main drift により固定点規律上無効化され、全 lane を新 base でやり直した（drift non-impact 証明は slice58-drift-non-impact.md、旧 base artifact は slice58-base-6d57971f/）。対象 parent は重複しない。coverage baseline は slice57 coverage audit の merged coverage（755行・550 Pass / 205 Required-or-NotRun / 0 Fail、PR #991 時点）をそのまま引き継ぐ。

K-GJ-01 全域、44 byte 超、cap 近傍、allocation failure、file/FS/recovery、Authorization/Recovery、製品全体保証、全域 Sync Commit はこの slice の保証範囲外である。今回の保証は固定長入力の short-tail outcome shard と selective regression に限る。

## verdict 要約

- 新規57 child: 57 Pass / 0 Fail / 0 NotRun-or-Missing。
- coverage accounting: 793 rows・607 Pass / 186 Required-or-NotRun / 0 Fail（全件 Pass 時の期待は793 rows・607 Pass / 186 Required-or-NotRun / 0 Fail）。
- mutation: killed（native detected=yes, Kani detected=yes, byte_equal=yes, post native exit=0, post Kani=passed）。
- production `journal.rs` 恒久 diff: なし。mutation 用の一時 diff だけを使い、byte-exact revert を確認対象とする。
- regression missing: 0、regression non-Pass: 0。
- lane ledger と raw log/exit artifact の機械一致 mismatch: 0。

## coverage accounting

baseline は slice57 coverage audit の merged coverage 755 rows・550 Pass / 205 Required-or-NotRun / 0 Fail（PR #991 時点）を直接使う。slice58 の対象選定と freeze は merge 済み origin/main d5725f2d で実施した。新たな historical artifact correction はない。

親19行を外し子57行を加える。actual verdict に従う merged coverage は 793 rows・607 Pass / 186 Required-or-NotRun / 0 Fail で、short-tail Required/NotRun は 107 件、header-only（T16〜T19 fixed-length parent）Required/NotRun は 20 件である。親/子/diagnostic run、solo rerun、control、solver probe、mutation run は coverage に二重計上しない。

## Kani lane

| lane | receipt | verdict | exit | matched | Verification Time | shell wall | cause |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| new p18_t06 first_bad_checksum | `slice58-p18-t06-first-bad-checksum` | Pass | 0 | 1 | 51.306538s | 148.354525s | - |
| new p18_t06 first_sequence_gap | `slice58-p18-t06-first-sequence-gap` | Pass | 0 | 1 | 54.241123s | 127.870636s | - |
| new p18_t06 first_accepted | `slice58-p18-t06-first-accepted` | Pass | 0 | 1 | 254.79709s | 382.50715s | - |
| new p17_t06 first_bad_checksum | `slice58-p17-t06-first-bad-checksum` | Pass | 0 | 1 | 71.003784s | 164.678437s | - |
| new p17_t06 first_sequence_gap | `slice58-p17-t06-first-sequence-gap` | Pass | 0 | 1 | 45.499958s | 177.664766s | - |
| new p17_t06 first_accepted | `slice58-p17-t06-first-accepted` | Pass | 0 | 1 | 219.94957s | 315.659614s | - |
| new p16_t06 first_bad_checksum | `slice58-p16-t06-first-bad-checksum` | Pass | 0 | 1 | 105.029274s | 223.242399s | - |
| new p16_t06 first_sequence_gap | `slice58-p16-t06-first-sequence-gap` | Pass | 0 | 1 | 77.926056s | 215.868504s | - |
| new p16_t06 first_accepted | `slice58-p16-t06-first-accepted` | Pass | 0 | 1 | 97.529976s | 202.04234s | - |
| new p15_t06 first_bad_checksum | `slice58-p15-t06-first-bad-checksum` | Pass | 0 | 1 | 44.006542s | 100.528806s | - |
| new p15_t06 first_sequence_gap | `slice58-p15-t06-first-sequence-gap` | Pass | 0 | 1 | 51.240444s | 121.041683s | - |
| new p15_t06 first_accepted | `slice58-p15-t06-first-accepted` | Pass | 0 | 1 | 112.76381s | 199.09266s | - |
| new p14_t06 first_bad_checksum | `slice58-p14-t06-first-bad-checksum` | Pass | 0 | 1 | 40.29952s | 96.009475s | - |
| new p14_t06 first_sequence_gap | `slice58-p14-t06-first-sequence-gap` | Pass | 0 | 1 | 37.94263s | 92.908907s | - |
| new p14_t06 first_accepted | `slice58-p14-t06-first-accepted` | Pass | 0 | 1 | 89.07096s | 149.015206s | - |
| new p13_t06 first_bad_checksum | `slice58-p13-t06-first-bad-checksum` | Pass | 0 | 1 | 38.038784s | 93.769952s | - |
| new p13_t06 first_sequence_gap | `slice58-p13-t06-first-sequence-gap` | Pass | 0 | 1 | 33.94514s | 86.509381s | - |
| new p13_t06 first_accepted | `slice58-p13-t06-first-accepted` | Pass | 0 | 1 | 92.15781s | 153.462858s | - |
| new p12_t06 first_bad_checksum | `slice58-p12-t06-first-bad-checksum` | Pass | 0 | 1 | 36.36425s | 92.050398s | - |
| new p12_t06 first_sequence_gap | `slice58-p12-t06-first-sequence-gap` | Pass | 0 | 1 | 46.436275s | 115.579535s | - |
| new p12_t06 first_accepted | `slice58-p12-t06-first-accepted` | Pass | 0 | 1 | 81.484314s | 143.942638s | - |
| new p11_t06 first_bad_checksum | `slice58-p11-t06-first-bad-checksum` | Pass | 0 | 1 | 33.958504s | 88.286025s | - |
| new p11_t06 first_sequence_gap | `slice58-p11-t06-first-sequence-gap` | Pass | 0 | 1 | 34.881996s | 96.252552s | - |
| new p11_t06 first_accepted | `slice58-p11-t06-first-accepted` | Pass | 0 | 1 | 106.41318s | 200.198919s | - |
| new p10_t06 first_bad_checksum | `slice58-p10-t06-first-bad-checksum` | Pass | 0 | 1 | 57.168407s | 125.656019s | - |
| new p10_t06 first_sequence_gap | `slice58-p10-t06-first-sequence-gap` | Pass | 0 | 1 | 36.262577s | 96.878772s | - |
| new p10_t06 first_accepted | `slice58-p10-t06-first-accepted` | Pass | 0 | 1 | 80.475624s | 142.398685s | - |
| new p09_t06 first_bad_checksum | `slice58-p09-t06-first-bad-checksum` | Pass | 0 | 1 | 32.9319s | 89.106331s | - |
| new p09_t06 first_sequence_gap | `slice58-p09-t06-first-sequence-gap` | Pass | 0 | 1 | 33.207592s | 87.591803s | - |
| new p09_t06 first_accepted | `slice58-p09-t06-first-accepted` | Pass | 0 | 1 | 76.10939s | 139.53851s | - |
| new p08_t06 first_bad_checksum | `slice58-p08-t06-first-bad-checksum` | Pass | 0 | 1 | 31.425556s | 85.470368s | - |
| new p08_t06 first_sequence_gap | `slice58-p08-t06-first-sequence-gap` | Pass | 0 | 1 | 33.291786s | 86.882014s | - |
| new p08_t06 first_accepted | `slice58-p08-t06-first-accepted` | Pass | 0 | 1 | 78.87873s | 138.445195s | - |
| new p07_t06 first_bad_checksum | `slice58-p07-t06-first-bad-checksum` | Pass | 0 | 1 | 31.443539s | 85.905522s | - |
| new p07_t06 first_sequence_gap | `slice58-p07-t06-first-sequence-gap` | Pass | 0 | 1 | 30.918608s | 84.541558s | - |
| new p07_t06 first_accepted | `slice58-p07-t06-first-accepted` | Pass | 0 | 1 | 67.75006s | 126.415604s | - |
| new p06_t06 first_bad_checksum | `slice58-p06-t06-first-bad-checksum` | Pass | 0 | 1 | 34.477177s | 91.949215s | - |
| new p06_t06 first_sequence_gap | `slice58-p06-t06-first-sequence-gap` | Pass | 0 | 1 | 30.90012s | 87.050848s | - |
| new p06_t06 first_accepted | `slice58-p06-t06-first-accepted` | Pass | 0 | 1 | 66.22967s | 124.74217s | - |
| new p05_t06 first_bad_checksum | `slice58-p05-t06-first-bad-checksum` | Pass | 0 | 1 | 43.676018s | 101.804555s | - |
| new p05_t06 first_sequence_gap | `slice58-p05-t06-first-sequence-gap` | Pass | 0 | 1 | 28.589615s | 83.76326s | - |
| new p05_t06 first_accepted | `slice58-p05-t06-first-accepted` | Pass | 0 | 1 | 68.83765s | 127.105147s | - |
| new p04_t06 first_bad_checksum | `slice58-p04-t06-first-bad-checksum` | Pass | 0 | 1 | 32.994938s | 90.327461s | - |
| new p04_t06 first_sequence_gap | `slice58-p04-t06-first-sequence-gap` | Pass | 0 | 1 | 30.834711s | 92.652366s | - |
| new p04_t06 first_accepted | `slice58-p04-t06-first-accepted` | Pass | 0 | 1 | 71.467896s | 129.494563s | - |
| new p03_t06 first_bad_checksum | `slice58-p03-t06-first-bad-checksum` | Pass | 0 | 1 | 26.17141s | 80.151836s | - |
| new p03_t06 first_sequence_gap | `slice58-p03-t06-first-sequence-gap` | Pass | 0 | 1 | 25.33993s | 78.234063s | - |
| new p03_t06 first_accepted | `slice58-p03-t06-first-accepted` | Pass | 0 | 1 | 58.290012s | 115.131974s | - |
| new p02_t06 first_bad_checksum | `slice58-p02-t06-first-bad-checksum` | Pass | 0 | 1 | 24.704601s | 78.44627s | - |
| new p02_t06 first_sequence_gap | `slice58-p02-t06-first-sequence-gap` | Pass | 0 | 1 | 24.927008s | 78.020227s | - |
| new p02_t06 first_accepted | `slice58-p02-t06-first-accepted` | Pass | 0 | 1 | 78.66717s | 137.202417s | - |
| new p01_t06 first_bad_checksum | `slice58-p01-t06-first-bad-checksum` | Pass | 0 | 1 | 25.76325s | 124.940549s | - |
| new p01_t06 first_sequence_gap | `slice58-p01-t06-first-sequence-gap` | Pass | 0 | 1 | 30.364347s | 85.715971s | - |
| new p01_t06 first_accepted | `slice58-p01-t06-first-accepted` | Pass | 0 | 1 | 51.716736s | 107.951413s | - |
| new p00_t06 first_bad_checksum | `slice58-p00-t06-first-bad-checksum` | Pass | 0 | 1 | 26.280714s | 79.737993s | - |
| new p00_t06 first_sequence_gap | `slice58-p00-t06-first-sequence-gap` | Pass | 0 | 1 | 25.415155s | 82.701782s | - |
| new p00_t06 first_accepted | `slice58-p00-t06-first-accepted` | Pass | 0 | 1 | 48.277283s | 103.556387s | - |
| len00 single regression | `slice58-exact-len00-single` | Pass | 0 | 1 | 0.49349s | 54.360858s | - |
| len01 single regression | `slice58-exact-len01-single` | Pass | 0 | 1 | 0.510142s | 51.276745s | - |
| bad header regression | `slice58-bad-header` | Pass | 0 | 1 | 10.900536s | 70.959427s | - |
| incomplete first regression | `slice58-incomplete-first` | Pass | 0 | 1 | 12.109319s | 64.209008s | - |
| K-GJ-02 regression | `slice58-kgj02` | Pass | 0 | 1 | 36.28782s | 90.921987s | - |
| K-GJ-03 regression | `slice58-kgj03` | Pass | 0 | 1 | 26.706741s | 91.173129s | - |
| class outcome regression | `slice58-class-p00-bad-checksum` | Pass | 0 | 1 | 26.949287s | 80.210823s | - |
| p11 accepted representative | `slice58-regression-p11-t00-first-accepted` | Pass | 0 | 1 | 107.77667s | 171.511578s | - |
| p05 accepted representative | `slice58-regression-p05-t08-first-accepted` | Pass | 0 | 1 | 73.39346s | 162.924682s | - |
| p08 accepted representative | `slice58-regression-p08-t14-first-accepted` | Pass | 0 | 1 | 90.95053s | 158.138207s | - |
| p12 bad checksum solver-boundary regression | `slice58-regression-p12-t00-first-bad-checksum` | Pass | 0 | 1 | 40.32048s | 100.205202s | - |
| p12 sequence gap solver-boundary regression | `slice58-regression-p12-t00-first-sequence-gap` | Pass | 0 | 1 | 40.21462s | 97.973214s | - |
| p12 accepted solver-boundary regression | `slice58-regression-p12-t00-first-accepted` | Pass | 0 | 1 | 91.14014s | 155.900983s | - |
| slice20 representative (p20_t04 first_bad_checksum) | `slice58-slice20-representative` | Pass | 0 | 1 | 56.023006s | 115.53079s | - |
| slice21 representative (p00_t16 accepted_declared_length) | `slice58-slice21-representative` | Pass | 0 | 1 | 59.09974s | 119.00758s | - |
| slice22 representative (p01_t17 accepted_bad_version) | `slice58-slice22-representative` | Pass | 0 | 1 | 154.6426s | 272.705121s | - |
| slice23 representative (p05_t07 first_sequence_gap) | `slice58-slice23-representative` | Pass | 0 | 1 | 76.393295s | 214.485046s | - |
| slice24 representative (p01_t00 first_bad_checksum) | `slice58-slice24-representative` | Pass | 0 | 1 | 103.62805s | 288.139606s | - |
| slice25 representative (p02_t00 first_accepted) | `slice58-slice25-representative` | Pass | 0 | 1 | 134.58282s | 260.190122s | - |
| slice26 representative (class payload24 accepted) | `slice58-slice26-representative` | Pass | 0 | 1 | 221.55632s | 289.232146s | - |
| slice27 representative (p03_t00 first_accepted) | `slice58-slice27-representative` | Pass | 0 | 1 | 227.31693s | 391.843473s | - |
| slice28 representative (p04_t00 first_bad_checksum) | `slice58-slice28-representative` | Pass | 0 | 1 | 47.1242s | 130.176294s | - |
| slice29 representative (p05_t00 first_bad_checksum) | `slice58-slice29-representative` | Pass | 0 | 1 | 90.77106s | 203.802652s | - |
| slice30 representative (p06_t00 first_bad_checksum) | `slice58-slice30-representative` | Pass | 0 | 1 | 38.92679s | 108.877562s | - |
| slice31 representative (p07_t00 first_bad_checksum) | `slice58-slice31-representative` | Pass | 0 | 1 | 66.67679s | 159.716811s | - |
| slice32 representative (p08_t00 first_bad_checksum) | `slice58-slice32-representative` | Pass | 0 | 1 | 94.50083s | 200.044571s | - |
| slice33 representative (p09_t00 first_bad_checksum) | `slice58-slice33-representative` | Pass | 0 | 1 | 119.559425s | 296.658486s | - |
| slice34 representative (p10_t00 first_bad_checksum) | `slice58-slice34-representative` | Pass | 0 | 1 | 134.68869s | 346.575908s | - |
| slice35 representative (p11_t00 first_bad_checksum) | `slice58-slice35-representative` | Pass | 0 | 1 | 96.99272s | 319.830284s | - |
| slice36 representative (p12_t00 first_bad_checksum) | `slice58-slice36-representative` | Pass | 0 | 1 | 79.69773s | 152.122972s | - |
| slice37 representative (p12_t00 first_accepted) | `slice58-slice37-representative` | Pass | 0 | 1 | 79.575066s | 122.689705s | - |
| slice38 representative (p13_t00 first_bad_checksum) | `slice58-slice38-representative` | Pass | 0 | 1 | 35.869038s | 91.814075s | - |
| slice39 representative (p14_t00 first_bad_checksum) | `slice58-slice39-representative` | Pass | 0 | 1 | 35.263145s | 89.548267s | - |
| slice47 representative (p15_t00 first_bad_checksum) | `slice58-slice47-representative` | Pass | 0 | 1 | 35.824028s | 88.003337s | - |
| slice48 representative (p01_t08 first_bad_checksum) | `slice58-slice48-representative` | Pass | 0 | 1 | 26.541918s | 83.196157s | - |
| slice49 representative (p04_t14 first_bad_checksum) | `slice58-slice49-representative` | Pass | 0 | 1 | 28.04304s | 84.884201s | - |
| slice50 representative (p22_t00 first_accepted) | `slice58-slice50-representative` | Pass | 0 | 1 | 119.23315s | 192.028219s | - |
| slice51 representative (p03_t19 accepted_declared_length) | `slice58-slice51-representative` | Pass | 0 | 1 | 174.17303s | 264.127377s | - |
| slice52 representative (p11_t13 first_accepted) | `slice58-slice52-representative` | Pass | 0 | 1 | 91.703964s | 168.464266s | - |
| slice53 representative (p12_t12 first_accepted) | `slice58-slice53-representative` | Pass | 0 | 1 | 94.12439s | 162.751582s | - |
| slice54 representative (p13_t11 first_accepted) | `slice58-slice54-representative` | Pass | 0 | 1 | 87.837456s | 153.104505s | - |
| slice55 representative (p14_t10 first_accepted) | `slice58-slice55-representative` | Pass | 0 | 1 | 88.64122s | 150.738932s | - |
| slice56 representative (p15_t09 first_accepted) | `slice58-slice56-representative` | Pass | 0 | 1 | 89.86922s | 148.956678s | - |
| slice57 representative (p17_t07 first_accepted) | `slice58-slice57-representative` | Pass | 0 | 1 | 126.4903s | 191.232511s | - |

pass 判定は exit 0、runner verdict pass、harnesses_matched=1、failed checks 0、raw log の `VERIFICATION:- SUCCESSFUL`、Verification Time 300秒以内をすべて満たす場合だけである。shell wall には compile/loading を含むため、Verification Time と区別する。zero-match、multi-match、external stop、timeout、OOM、inconclusive、solver crash、infrastructure failure、unwinding assertion failure は Pass にしない。

## cost policy

初回実行で非 Pass 判定となった lane を artifact 保存のうえ serial で再実行し、dedup 後の verdict はすべて Pass である。対象は `slice58-slice26-representative`（初回 Resource Limit / external CBMC timeout）。再実行の Verification Time は 221.6〜221.6 秒 で 300 秒 budget を下回り、cost spike は再現しなかった。control 比較、solver probe、予防的 solver 変更はない。

### rerun の切り分け

- `slice58-slice26-representative`: 初回 NotRun/Resource Limit / external CBMC timeout（failed checks=None/None、VT=-s）、最終 Pass。初回 artifact は `*.attempt1-fail.*` として保存

coverage/lane 集計は dedup 後の最終 verdict のみを使い、初回非 Pass 行は rerun 記録として JSONL に残る。

default CaDiCaL を canonical とし、新規 child へ予防的な kissat は付けていない。slice58 でも kissat 等の solver 変更を全面的に禁止する。direct cargo/kani や direct `--solver` probe は auxiliary であり、coverage や canonical verdict には使わない。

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

mutation id は `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE58`。accepted record payload copy を empty slice へ変え、native oracle と `trailing::outcomes::p18_t06::first_accepted` selective Kani で検出を確認する。verdict、hash、diff artifact、post-revert rerun は `mutation-runs.jsonl`・`slice58-payload-copy-mutation.diff`・`slice58-mutation-native*.log.gz`・対象 Kani artifact を正本とする。

## lane ledger / evidence integrity

lane ledger は `slice58-lane-ledger.md`、機械照合結果は `slice58-lane-audit.json` にある。全 Kani lane について ledger verdict、JSONL row、raw log artifact SHA-256、exit artifact integer、OS/arch、開始/終了 HEAD を照合し、mismatch は 0 件である。未実行 lane は Pass にせず Missing/NotRun として残す。evidence は文字列置換や stale log から作らず、実 lane 実行の raw artifact と JSONL から機械抽出した。抽出スクリプトは `slice58-finalize.py`、入力は `formal-proof-runs.jsonl`、`mutation-runs.jsonl`、各 `.log.gz`/`.exit`/`.metadata.json` である。

## fixed-point / dirty-worktree measurement

Kani lane と native lane は measurement surface を commit 済み HEAD に固定して実行した。slice58 formal proof row の distinct target HEAD は ['177fe0283b06c88aa67c7c59abb76553d3d7c5a8'] である。evidence/docs-only commit 後の final head は自分自身の log に埋め込めないため、「final HEAD で実行した」とは記録しない。measurement surface diff の確認結果は `slice58-measurement-surface.md` に記録する。mutation mutant だけは意図的な dirty-worktree measurement であり、baseline/revert/mutant を混同しない。mutation 以外で dirty measurement と記録された row: ['slice58-postrevert-p18-t06-first-accepted']。

## 環境と直列性

各 Kani lane は `KANI_JOBS=1` で実行した。全 lane を serial（KANI_JOBS=1・同時1 stream）で実行した。freeze 時の WSL precheck（`slice58-wsl-precheck.txt`）で WSL available memory と top RSS を記録する。第1回 lane（base 6d57971f）では lane 実行中に audio-lens リポジトリの al-media Kani lane（cbmc 1 stream、synvelis とは別 product の検証）の併走を process 一覧で確認し、併走時間帯に重い regression leg 3件が external CBMC timeout で NotRun となり solo rerun で Pass、p04_t06 first_accepted は Verification Time 283.4 秒の境界近傍観測があった（詳細は slice58-base-6d57971f/ の退避 artifact と slice58-drift-non-impact.md）。その後の固定点規律に基づく全 lane 再実行（base d5725f2d）での併走・timeout・cost の有無は actual verdict に従う。各 artifact の `.process.jsonl.gz` に process tree、sampled RSS、external timeout の有無を残した。sampled RSS は exact peak ではない。slice58 lane の最大 sampled tree RSS は 6627384 KiB、最大 sampled CBMC RSS は 4166944 KiB だった。runner observability（内蔵 peak memory、詳細 cause classifier）は lease 外残件である。

## 残件

- K-GJ-01 全域は Required / NotRun。T=1〜T=5 の short-tail と T=16〜T=18 の header-only 残り、T=20〜T=24 の second-frame 領域に残余 parent がある。T=6 系列は本 slice で完結（全件 Pass 時）、T=7 系列は slice57（PR #991、merge 済み）、T=9 系列は slice56（PR #990、merge 済み）、T=10 系列は slice55（PR #989、merge 済み）、T=11 系列は slice54（PR #988、merge 済み）、T=12 系列は slice53（PR #987、merge 済み）、T=13 系列は slice52（PR #985、merge 済み）、T=19 系列は slice51（PR #984、merge 済み）、T=0 系列は slice50（PR #981、merge 済み）、T=14 系列は slice49（PR #980、merge 済み）、T=8 系列は slice48（PR #979、merge 済み）、T=15 系列は slice34 で完結済み。
- 19 parent は medium cost risk であり、300秒境界近傍または timeout が出た場合の再発リスクは actual verdict に従って残る。
- slice37 で採用済みの p12_t00 accepted kissat は solver-specific cost への既存依存であり、slice58 では変更していない。
- coverage baseline は slice57 merged coverage（755 rows・550 Pass / 205 Required-or-NotRun / 0 Fail）で再計上済み。target audit の freeze 記録は merge 済み origin/main d5725f2d のものとして保持する。
- cost 支配因は未確定であり、runner の solver 入口、cause classifier、exact peak memory 計測は lease 外の整備残件である。
- docs index は Coordinator が統合時に整備する。
- 全域 Sync Commit は K-GJ-01 が全域 Pass しない限り更新しない。

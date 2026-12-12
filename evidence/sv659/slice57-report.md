# slice57 report — K-GJ-01 gateway replay proof decomposition (T=7 series completion)

生成時刻: 2026-12-12T19:14:23.923024Z

## 対象と保証範囲

slice57 では、fixed-length short-tail（`T < 16`）の残り17 parent `trailing::p17::t07`（n=44）から `trailing::p00::t07`（n=27）まで全17件（いずれも medium cost risk、P05 は slice23 で分解済みのため対象外）を、既存 `short_tail_outcomes!` macro invocation の追加だけで first outcome shard へ coverage-preserving に分解した。T=7 系列（P00〜P17）の残り全件であり、分解・直接 Pass 済みの parent はない。本 slice の51 child がすべて Pass すれば T=7 系列は slice34 の T=15 系列、slice48 の T=8 系列、slice49 の T=14 系列、slice50 の T=0 系列、slice51 の T=19 header-only 系列、slice52 の T=13 系列、slice53 の T=12 系列、slice54 の T=11 系列、slice55 の T=10 系列、slice56 の T=9 系列に続く完結系列となる。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。solver attribute、solver 導入、runner solver 入口変更はない。

slice56（PR #990、T=9 系列）は merge 済みであり、本 slice は merge 後の origin/main 917d9e26 を直接 base として lane を実行した。対象 parent は重複しない。coverage baseline は slice56 coverage audit の merged coverage（721行・499 Pass / 222 Required-or-NotRun / 0 Fail、PR #990 時点）をそのまま引き継ぐ。

K-GJ-01 全域、44 byte 超、cap 近傍、allocation failure、file/FS/recovery、Authorization/Recovery、製品全体保証、全域 Sync Commit はこの slice の保証範囲外である。今回の保証は固定長入力の short-tail outcome shard と selective regression に限る。

## verdict 要約

- 新規51 child: 51 Pass / 0 Fail / 0 NotRun-or-Missing。
- coverage accounting: 755 rows・550 Pass / 205 Required-or-NotRun / 0 Fail（全件 Pass 時の期待は755 rows・550 Pass / 205 Required-or-NotRun / 0 Fail）。
- mutation: killed（native detected=yes, Kani detected=yes, byte_equal=yes, post native exit=0, post Kani=passed）。
- production `journal.rs` 恒久 diff: なし。mutation 用の一時 diff だけを使い、byte-exact revert を確認対象とする。
- regression missing: 0、regression non-Pass: 0。
- lane ledger と raw log/exit artifact の機械一致 mismatch: 0。

## coverage accounting

baseline は slice56 coverage audit の merged coverage 721 rows・499 Pass / 222 Required-or-NotRun / 0 Fail（PR #990 時点）を直接使う。slice57 の対象選定と freeze は merge 済み origin/main 917d9e26 で実施した。新たな historical artifact correction はない。

親17行を外し子51行を加える。actual verdict に従う merged coverage は 755 rows・550 Pass / 205 Required-or-NotRun / 0 Fail で、short-tail Required/NotRun は 126 件、header-only（T16〜T19 fixed-length parent）Required/NotRun は 20 件である。親/子/diagnostic run、solo rerun、control、solver probe、mutation run は coverage に二重計上しない。

## Kani lane

| lane | receipt | verdict | exit | matched | Verification Time | shell wall | cause |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| new p17_t07 first_bad_checksum | `slice57-p17-t07-first-bad-checksum` | Pass | 0 | 1 | 43.48859s | 142.312166s | - |
| new p17_t07 first_sequence_gap | `slice57-p17-t07-first-sequence-gap` | Pass | 0 | 1 | 44.270195s | 102.537846s | - |
| new p17_t07 first_accepted | `slice57-p17-t07-first-accepted` | Pass | 0 | 1 | 99.35262s | 162.206728s | - |
| new p16_t07 first_bad_checksum | `slice57-p16-t07-first-bad-checksum` | Pass | 0 | 1 | 35.412506s | 88.32953s | - |
| new p16_t07 first_sequence_gap | `slice57-p16-t07-first-sequence-gap` | Pass | 0 | 1 | 35.735626s | 112.813639s | - |
| new p16_t07 first_accepted | `slice57-p16-t07-first-accepted` | Pass | 0 | 1 | 92.73651s | 149.951117s | - |
| new p15_t07 first_bad_checksum | `slice57-p15-t07-first-bad-checksum` | Pass | 0 | 1 | 39.47136s | 96.59044s | - |
| new p15_t07 first_sequence_gap | `slice57-p15-t07-first-sequence-gap` | Pass | 0 | 1 | 39.23704s | 95.20353s | - |
| new p15_t07 first_accepted | `slice57-p15-t07-first-accepted` | Pass | 0 | 1 | 92.86882s | 154.637219s | - |
| new p14_t07 first_bad_checksum | `slice57-p14-t07-first-bad-checksum` | Pass | 0 | 1 | 39.137497s | 92.42201s | - |
| new p14_t07 first_sequence_gap | `slice57-p14-t07-first-sequence-gap` | Pass | 0 | 1 | 39.358242s | 99.776137s | - |
| new p14_t07 first_accepted | `slice57-p14-t07-first-accepted` | Pass | 0 | 1 | 93.811584s | 156.466724s | - |
| new p13_t07 first_bad_checksum | `slice57-p13-t07-first-bad-checksum` | Pass | 0 | 1 | 34.130604s | 88.675684s | - |
| new p13_t07 first_sequence_gap | `slice57-p13-t07-first-sequence-gap` | Pass | 0 | 1 | 35.375755s | 88.579824s | - |
| new p13_t07 first_accepted | `slice57-p13-t07-first-accepted` | Pass | 0 | 1 | 92.05481s | 152.552806s | - |
| new p12_t07 first_bad_checksum | `slice57-p12-t07-first-bad-checksum` | Pass | 0 | 1 | 45.168964s | 102.785064s | - |
| new p12_t07 first_sequence_gap | `slice57-p12-t07-first-sequence-gap` | Pass | 0 | 1 | 40.163193s | 101.318521s | - |
| new p12_t07 first_accepted | `slice57-p12-t07-first-accepted` | Pass | 0 | 1 | 81.55676s | 140.394347s | - |
| new p11_t07 first_bad_checksum | `slice57-p11-t07-first-bad-checksum` | Pass | 0 | 1 | 32.480198s | 84.683836s | - |
| new p11_t07 first_sequence_gap | `slice57-p11-t07-first-sequence-gap` | Pass | 0 | 1 | 37.073563s | 95.58468s | - |
| new p11_t07 first_accepted | `slice57-p11-t07-first-accepted` | Pass | 0 | 1 | 98.94582s | 161.629601s | - |
| new p10_t07 first_bad_checksum | `slice57-p10-t07-first-bad-checksum` | Pass | 0 | 1 | 33.811283s | 89.668106s | - |
| new p10_t07 first_sequence_gap | `slice57-p10-t07-first-sequence-gap` | Pass | 0 | 1 | 35.516247s | 90.618712s | - |
| new p10_t07 first_accepted | `slice57-p10-t07-first-accepted` | Pass | 0 | 1 | 104.19407s | 169.510226s | - |
| new p09_t07 first_bad_checksum | `slice57-p09-t07-first-bad-checksum` | Pass | 0 | 1 | 34.003933s | 89.216543s | - |
| new p09_t07 first_sequence_gap | `slice57-p09-t07-first-sequence-gap` | Pass | 0 | 1 | 33.340393s | 88.173394s | - |
| new p09_t07 first_accepted | `slice57-p09-t07-first-accepted` | Pass | 0 | 1 | 78.2049s | 138.698747s | - |
| new p08_t07 first_bad_checksum | `slice57-p08-t07-first-bad-checksum` | Pass | 0 | 1 | 31.786474s | 86.733105s | - |
| new p08_t07 first_sequence_gap | `slice57-p08-t07-first-sequence-gap` | Pass | 0 | 1 | 32.54523s | 86.787206s | - |
| new p08_t07 first_accepted | `slice57-p08-t07-first-accepted` | Pass | 0 | 1 | 77.75969s | 137.989633s | - |
| new p07_t07 first_bad_checksum | `slice57-p07-t07-first-bad-checksum` | Pass | 0 | 1 | 32.30884s | 87.820026s | - |
| new p07_t07 first_sequence_gap | `slice57-p07-t07-first-sequence-gap` | Pass | 0 | 1 | 32.094166s | 87.613613s | - |
| new p07_t07 first_accepted | `slice57-p07-t07-first-accepted` | Pass | 0 | 1 | 65.83706s | 125.182678s | - |
| new p06_t07 first_bad_checksum | `slice57-p06-t07-first-bad-checksum` | Pass | 0 | 1 | 31.460121s | 85.945256s | - |
| new p06_t07 first_sequence_gap | `slice57-p06-t07-first-sequence-gap` | Pass | 0 | 1 | 46.904037s | 130.958514s | - |
| new p06_t07 first_accepted | `slice57-p06-t07-first-accepted` | Pass | 0 | 1 | 100.09794s | 174.818036s | - |
| new p04_t07 first_bad_checksum | `slice57-p04-t07-first-bad-checksum` | Pass | 0 | 1 | 43.873356s | 113.393851s | - |
| new p04_t07 first_sequence_gap | `slice57-p04-t07-first-sequence-gap` | Pass | 0 | 1 | 95.731094s | 265.941327s | - |
| new p04_t07 first_accepted | `slice57-p04-t07-first-accepted` | Pass | 0 | 1 | 65.664474s | 123.666182s | - |
| new p03_t07 first_bad_checksum | `slice57-p03-t07-first-bad-checksum` | Pass | 0 | 1 | 26.96531s | 81.050996s | - |
| new p03_t07 first_sequence_gap | `slice57-p03-t07-first-sequence-gap` | Pass | 0 | 1 | 26.952423s | 79.93154s | - |
| new p03_t07 first_accepted | `slice57-p03-t07-first-accepted` | Pass | 0 | 1 | 81.39181s | 140.178136s | - |
| new p02_t07 first_bad_checksum | `slice57-p02-t07-first-bad-checksum` | Pass | 0 | 1 | 33.04353s | 91.187121s | - |
| new p02_t07 first_sequence_gap | `slice57-p02-t07-first-sequence-gap` | Pass | 0 | 1 | 29.708958s | 95.323486s | - |
| new p02_t07 first_accepted | `slice57-p02-t07-first-accepted` | Pass | 0 | 1 | 80.65625s | 148.046368s | - |
| new p01_t07 first_bad_checksum | `slice57-p01-t07-first-bad-checksum` | Pass | 0 | 1 | 28.904097s | 90.313259s | - |
| new p01_t07 first_sequence_gap | `slice57-p01-t07-first-sequence-gap` | Pass | 0 | 1 | 27.448605s | 86.968343s | - |
| new p01_t07 first_accepted | `slice57-p01-t07-first-accepted` | Pass | 0 | 1 | 62.824867s | 141.521495s | - |
| new p00_t07 first_bad_checksum | `slice57-p00-t07-first-bad-checksum` | Pass | 0 | 1 | 26.74613s | 88.726121s | - |
| new p00_t07 first_sequence_gap | `slice57-p00-t07-first-sequence-gap` | Pass | 0 | 1 | 26.623823s | 87.984757s | - |
| new p00_t07 first_accepted | `slice57-p00-t07-first-accepted` | Pass | 0 | 1 | 27.103174s | 91.472003s | - |
| len00 single regression | `slice57-exact-len00-single` | Pass | 0 | 1 | 0.571117s | 57.793639s | - |
| len01 single regression | `slice57-exact-len01-single` | Pass | 0 | 1 | 0.640473s | 63.652006s | - |
| bad header regression | `slice57-bad-header` | Pass | 0 | 1 | 14.84852s | 81.978746s | - |
| incomplete first regression | `slice57-incomplete-first` | Pass | 0 | 1 | 15.833603s | 84.221142s | - |
| K-GJ-02 regression | `slice57-kgj02` | Pass | 0 | 1 | 45.838604s | 115.9184s | - |
| K-GJ-03 regression | `slice57-kgj03` | Pass | 0 | 1 | 34.012066s | 102.429193s | - |
| class outcome regression | `slice57-class-p00-bad-checksum` | Pass | 0 | 1 | 33.608765s | 102.342299s | - |
| p11 accepted representative | `slice57-regression-p11-t00-first-accepted` | Pass | 0 | 1 | 105.89806s | 181.80384s | - |
| p05 accepted representative | `slice57-regression-p05-t08-first-accepted` | Pass | 0 | 1 | 82.43619s | 156.863355s | - |
| p08 accepted representative | `slice57-regression-p08-t14-first-accepted` | Pass | 0 | 1 | 97.59995s | 173.252912s | - |
| p12 bad checksum solver-boundary regression | `slice57-regression-p12-t00-first-bad-checksum` | Pass | 0 | 1 | 38.640625s | 98.372548s | - |
| p12 sequence gap solver-boundary regression | `slice57-regression-p12-t00-first-sequence-gap` | Pass | 0 | 1 | 38.25052s | 97.55544s | - |
| p12 accepted solver-boundary regression | `slice57-regression-p12-t00-first-accepted` | Pass | 0 | 1 | 88.31495s | 155.952643s | - |
| slice20 representative (p20_t04 first_bad_checksum) | `slice57-slice20-representative` | Pass | 0 | 1 | 55.742523s | 116.310018s | - |
| slice21 representative (p00_t16 accepted_declared_length) | `slice57-slice21-representative` | Pass | 0 | 1 | 48.61494s | 106.860521s | - |
| slice22 representative (p01_t17 accepted_bad_version) | `slice57-slice22-representative` | Pass | 0 | 1 | 270.1475s | 382.420949s | - |
| slice23 representative (p05_t07 first_sequence_gap) | `slice57-slice23-representative` | Pass | 0 | 1 | 27.82593s | 93.312348s | - |
| slice24 representative (p01_t00 first_bad_checksum) | `slice57-slice24-representative` | Pass | 0 | 1 | 23.182947s | 72.624686s | - |
| slice25 representative (p02_t00 first_accepted) | `slice57-slice25-representative` | Pass | 0 | 1 | 51.208443s | 106.606688s | - |
| slice26 representative (class payload24 accepted) | `slice57-slice26-representative` | Pass | 0 | 1 | 131.25713s | 195.576446s | - |
| slice27 representative (p03_t00 first_accepted) | `slice57-slice27-representative` | Pass | 0 | 1 | 104.436455s | 165.368014s | - |
| slice28 representative (p04_t00 first_bad_checksum) | `slice57-slice28-representative` | Pass | 0 | 1 | 43.960236s | 145.81154s | - |
| slice29 representative (p05_t00 first_bad_checksum) | `slice57-slice29-representative` | Pass | 0 | 1 | 37.438786s | 122.147855s | - |
| slice30 representative (p06_t00 first_bad_checksum) | `slice57-slice30-representative` | Pass | 0 | 1 | 32.95408s | 93.725094s | - |
| slice31 representative (p07_t00 first_bad_checksum) | `slice57-slice31-representative` | Pass | 0 | 1 | 33.00329s | 88.97284s | - |
| slice32 representative (p08_t00 first_bad_checksum) | `slice57-slice32-representative` | Pass | 0 | 1 | 35.67825s | 105.533778s | - |
| slice33 representative (p09_t00 first_bad_checksum) | `slice57-slice33-representative` | Pass | 0 | 1 | 39.954803s | 94.59207s | - |
| slice34 representative (p10_t00 first_bad_checksum) | `slice57-slice34-representative` | Pass | 0 | 1 | 81.92282s | 157.087418s | - |
| slice35 representative (p11_t00 first_bad_checksum) | `slice57-slice35-representative` | Pass | 0 | 1 | 39.053406s | 114.782982s | - |
| slice36 representative (p12_t00 first_bad_checksum) | `slice57-slice36-representative` | Pass | 0 | 1 | 39.14545s | 104.215929s | - |
| slice37 representative (p12_t00 first_accepted) | `slice57-slice37-representative` | Pass | 0 | 1 | 86.3318s | 131.911291s | - |
| slice38 representative (p13_t00 first_bad_checksum) | `slice57-slice38-representative` | Pass | 0 | 1 | 46.66146s | 99.688946s | - |
| slice39 representative (p14_t00 first_bad_checksum) | `slice57-slice39-representative` | Pass | 0 | 1 | 45.65291s | 109.266181s | - |
| slice47 representative (p15_t00 first_bad_checksum) | `slice57-slice47-representative` | Pass | 0 | 1 | 45.82265s | 113.603216s | - |
| slice48 representative (p01_t08 first_bad_checksum) | `slice57-slice48-representative` | Pass | 0 | 1 | 38.273224s | 114.085007s | - |
| slice49 representative (p04_t14 first_bad_checksum) | `slice57-slice49-representative` | Pass | 0 | 1 | 25.585382s | 97.119371s | - |
| slice50 representative (p22_t00 first_accepted) | `slice57-slice50-representative` | Pass | 0 | 1 | 123.52535s | 186.142066s | - |
| slice51 representative (p03_t19 accepted_declared_length) | `slice57-slice51-representative` | Pass | 0 | 1 | 150.2425s | 227.490179s | - |
| slice52 representative (p11_t13 first_accepted) | `slice57-slice52-representative` | Pass | 0 | 1 | 100.34083s | 176.784654s | - |
| slice53 representative (p12_t12 first_accepted) | `slice57-slice53-representative` | Pass | 0 | 1 | 84.745125s | 152.123368s | - |
| slice54 representative (p13_t11 first_accepted) | `slice57-slice54-representative` | Pass | 0 | 1 | 85.0338s | 144.112442s | - |
| slice55 representative (p14_t10 first_accepted) | `slice57-slice55-representative` | Pass | 0 | 1 | 82.95263s | 139.767487s | - |
| slice56 representative (p15_t09 first_accepted) | `slice57-slice56-representative` | Pass | 0 | 1 | 87.111206s | 144.088202s | - |

pass 判定は exit 0、runner verdict pass、harnesses_matched=1、failed checks 0、raw log の `VERIFICATION:- SUCCESSFUL`、Verification Time 300秒以内をすべて満たす場合だけである。shell wall には compile/loading を含むため、Verification Time と区別する。zero-match、multi-match、external stop、timeout、OOM、inconclusive、solver crash、infrastructure failure、unwinding assertion failure は Pass にしない。

## cost policy

cost spike と external timeout は新規51 childでは観測されなかった。solo rerun、control 比較、solver probe は実施せず、予防的 solver 変更もない。

default CaDiCaL を canonical とし、新規 child へ予防的な kissat は付けていない。slice57 でも kissat 等の solver 変更を全面的に禁止する。direct cargo/kani や direct `--solver` probe は auxiliary であり、coverage や canonical verdict には使わない。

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

mutation id は `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE57`。accepted record payload copy を empty slice へ変え、native oracle と `trailing::outcomes::p17_t07::first_accepted` selective Kani で検出を確認する。verdict、hash、diff artifact、post-revert rerun は `mutation-runs.jsonl`・`slice57-payload-copy-mutation.diff`・`slice57-mutation-native*.log.gz`・対象 Kani artifact を正本とする。

## lane ledger / evidence integrity

lane ledger は `slice57-lane-ledger.md`、機械照合結果は `slice57-lane-audit.json` にある。全 Kani lane について ledger verdict、JSONL row、raw log artifact SHA-256、exit artifact integer、OS/arch、開始/終了 HEAD を照合し、mismatch は 0 件である。未実行 lane は Pass にせず Missing/NotRun として残す。evidence は文字列置換や stale log から作らず、実 lane 実行の raw artifact と JSONL から機械抽出した。抽出スクリプトは `slice57-finalize.py`、入力は `formal-proof-runs.jsonl`、`mutation-runs.jsonl`、各 `.log.gz`/`.exit`/`.metadata.json` である。

## fixed-point / dirty-worktree measurement

Kani lane と native lane は measurement surface を commit 済み HEAD に固定して実行した。slice57 formal proof row の distinct target HEAD は ['8e843e71deef18f212518ccd117ee10db070059a'] である。evidence/docs-only commit 後の final head は自分自身の log に埋め込めないため、「final HEAD で実行した」とは記録しない。measurement surface diff の確認結果は `slice57-measurement-surface.md` に記録する。mutation mutant だけは意図的な dirty-worktree measurement であり、baseline/revert/mutant を混同しない。mutation 以外で dirty measurement と記録された row: ['slice57-postrevert-p17-t07-first-accepted']。

## 環境と直列性

各 Kani lane は `KANI_JOBS=1` で実行した。全 lane を serial（KANI_JOBS=1・同時1 stream）で実行した。freeze 時の WSL precheck（`slice57-wsl-precheck.txt`）では WSL は 31 GiB 中 available 約30 GiB・16 core で、他リポジトリを含む競合 Kani lane は観測されなかった。本 slice の lane は synvelis-gateway 内で serial のまま Verification Time 300 秒以内で完走し、他 lane との干渉による timeout・cost spike は観測されなかった。各 artifact の `.process.jsonl.gz` に process tree、sampled RSS、external timeout の有無を残した。sampled RSS は exact peak ではない。slice57 lane の最大 sampled tree RSS は 6474652 KiB、最大 sampled CBMC RSS は 4172236 KiB だった。runner observability（内蔵 peak memory、詳細 cause classifier）は lease 外残件である。

## 残件

- K-GJ-01 全域は Required / NotRun。T=1〜T=6 の short-tail 大半と T=16〜T=18 の header-only 残り、T=20〜T=24 の second-frame 領域に残余 parent がある。T=7 系列は本 slice で完結（全件 Pass 時、P05 は slice23 で分解済み）、T=9 系列は slice56（PR #990、merge 済み）、T=10 系列は slice55（PR #989、merge 済み）、T=11 系列は slice54（PR #988、merge 済み）、T=12 系列は slice53（PR #987、merge 済み）、T=13 系列は slice52（PR #985、merge 済み）、T=19 系列は slice51（PR #984、merge 済み）、T=0 系列は slice50（PR #981、merge 済み）、T=14 系列は slice49（PR #980、merge 済み）、T=8 系列は slice48（PR #979、merge 済み）、T=15 系列は slice34 で完結済み。
- 17 parent は medium cost risk であり、300秒境界近傍または timeout が出た場合の再発リスクは actual verdict に従って残る。
- slice37 で採用済みの p12_t00 accepted kissat は solver-specific cost への既存依存であり、slice57 では変更していない。
- coverage baseline は slice56 merged coverage（721 rows・499 Pass / 222 Required-or-NotRun / 0 Fail）で再計上済み。target audit の freeze 記録は merge 済み origin/main 917d9e26 のものとして保持する。
- cost 支配因は未確定であり、runner の solver 入口、cause classifier、exact peak memory 計測は lease 外の整備残件である。
- docs index は Coordinator が統合時に整備する。
- 全域 Sync Commit は K-GJ-01 が全域 Pass しない限り更新しない。

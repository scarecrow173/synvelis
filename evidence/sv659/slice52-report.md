# slice52 report — K-GJ-01 gateway replay proof decomposition (T=13 series completion)

生成時刻: 2026-12-11T14:19:57.077494Z

## 対象と保証範囲

slice52 では、fixed-length short-tail（`T < 16`）の12 parent `trailing::p11::t13`（n=44）から `trailing::p00::t13`（n=33）まで全12件（いずれも medium cost risk）を、既存 `short_tail_outcomes!` macro invocation の追加だけで first outcome shard へ coverage-preserving に分解した。T=13 系列（P00〜P11）の残り全件であり、分解・直接 Pass 済みの parent はない。本 slice の36 child がすべて Pass すれば T=13 系列は slice34 の T=15 系列、slice48 の T=8 系列、slice49 の T=14 系列、slice50 の T=0 系列、slice51 の T=19 header-only 系列に続く完結系列となる。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。solver attribute、solver 導入、runner solver 入口変更はない。

slice51（PR #984、T=19 header-only 系列）は merge 済みであり、本 slice はその merge head 52e8bcc8 を base として lane を実行した。対象 parent は重複しない。coverage baseline は slice51 merged coverage（581行・289 Pass / 292 Required-or-NotRun / 0 Fail）をそのまま引き継ぐ。

K-GJ-01 全域、44 byte 超、cap 近傍、allocation failure、file/FS/recovery、Authorization/Recovery、製品全体保証、全域 Sync Commit はこの slice の保証範囲外である。今回の保証は固定長入力の short-tail outcome shard と selective regression に限る。

## verdict 要約

- 新規36 child: 36 Pass / 0 Fail / 0 NotRun-or-Missing。
- coverage accounting: 605 rows・325 Pass / 280 Required-or-NotRun / 0 Fail（全件 Pass 時の期待は605 rows・325 Pass / 280 Required-or-NotRun / 0 Fail）。
- mutation: killed（native detected=yes, Kani detected=yes, byte_equal=yes, post native exit=0, post Kani=passed）。
- production `journal.rs` 恒久 diff: なし。mutation 用の一時 diff だけを使い、byte-exact revert を確認対象とする。
- regression missing: 0、regression non-Pass: 0。
- lane ledger と raw log/exit artifact の機械一致 mismatch: 0。

## coverage accounting

baseline は merge 後の main coverage、すなわち slice51 coverage audit の merged coverage 581 rows・289 Pass / 292 Required-or-NotRun / 0 Fail（PR #984 取込済み）を直接使う。slice52 の対象選定と freeze は同 base 52e8bcc8 で実施した。新たな historical artifact correction はない。

親12行を外し子36行を加える。actual verdict に従う merged coverage は 605 rows・325 Pass / 280 Required-or-NotRun / 0 Fail で、short-tail Required/NotRun は 201 件、header-only（T16〜T19 fixed-length parent）Required/NotRun は 20 件である。親/子/diagnostic run、solo rerun、control、solver probe、mutation run、pipeline smoke run（`slice52-smoke-p00-t13-first-bad-checksum`）は coverage に二重計上しない。

## Kani lane

| lane | receipt | verdict | exit | matched | Verification Time | shell wall | cause |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| new p11_t13 first_bad_checksum | `slice52-p11-t13-first-bad-checksum` | Pass | 0 | 1 | 33.70118s | 85.678924s | - |
| new p11_t13 first_sequence_gap | `slice52-p11-t13-first-sequence-gap` | Pass | 0 | 1 | 48.591396s | 105.754896s | - |
| new p11_t13 first_accepted | `slice52-p11-t13-first-accepted` | Pass | 0 | 1 | 87.34523s | 145.129312s | - |
| new p10_t13 first_bad_checksum | `slice52-p10-t13-first-bad-checksum` | Pass | 0 | 1 | 33.13099s | 86.650763s | - |
| new p10_t13 first_sequence_gap | `slice52-p10-t13-first-sequence-gap` | Pass | 0 | 1 | 32.988644s | 84.820419s | - |
| new p10_t13 first_accepted | `slice52-p10-t13-first-accepted` | Pass | 0 | 1 | 77.325935s | 136.778799s | - |
| new p09_t13 first_bad_checksum | `slice52-p09-t13-first-bad-checksum` | Pass | 0 | 1 | 31.009954s | 82.822507s | - |
| new p09_t13 first_sequence_gap | `slice52-p09-t13-first-sequence-gap` | Pass | 0 | 1 | 31.47275s | 81.919054s | - |
| new p09_t13 first_accepted | `slice52-p09-t13-first-accepted` | Pass | 0 | 1 | 74.293465s | 129.084487s | - |
| new p08_t13 first_bad_checksum | `slice52-p08-t13-first-bad-checksum` | Pass | 0 | 1 | 30.147724s | 82.103641s | - |
| new p08_t13 first_sequence_gap | `slice52-p08-t13-first-sequence-gap` | Pass | 0 | 1 | 30.24684s | 81.696155s | - |
| new p08_t13 first_accepted | `slice52-p08-t13-first-accepted` | Pass | 0 | 1 | 74.70913s | 129.967939s | - |
| new p07_t13 first_bad_checksum | `slice52-p07-t13-first-bad-checksum` | Pass | 0 | 1 | 30.152113s | 80.809751s | - |
| new p07_t13 first_sequence_gap | `slice52-p07-t13-first-sequence-gap` | Pass | 0 | 1 | 29.461855s | 80.125336s | - |
| new p07_t13 first_accepted | `slice52-p07-t13-first-accepted` | Pass | 0 | 1 | 69.26592s | 123.010265s | - |
| new p06_t13 first_bad_checksum | `slice52-p06-t13-first-bad-checksum` | Pass | 0 | 1 | 30.791769s | 81.566169s | - |
| new p06_t13 first_sequence_gap | `slice52-p06-t13-first-sequence-gap` | Pass | 0 | 1 | 28.311789s | 79.268282s | - |
| new p06_t13 first_accepted | `slice52-p06-t13-first-accepted` | Pass | 0 | 1 | 73.54208s | 129.701302s | - |
| new p05_t13 first_bad_checksum | `slice52-p05-t13-first-bad-checksum` | Pass | 0 | 1 | 35.0171s | 89.236495s | - |
| new p05_t13 first_sequence_gap | `slice52-p05-t13-first-sequence-gap` | Pass | 0 | 1 | 27.8044s | 77.967056s | - |
| new p05_t13 first_accepted | `slice52-p05-t13-first-accepted` | Pass | 0 | 1 | 60.772854s | 114.055604s | - |
| new p04_t13 first_bad_checksum | `slice52-p04-t13-first-bad-checksum` | Pass | 0 | 1 | 24.529617s | 74.087925s | - |
| new p04_t13 first_sequence_gap | `slice52-p04-t13-first-sequence-gap` | Pass | 0 | 1 | 35.570618s | 103.304258s | - |
| new p04_t13 first_accepted | `slice52-p04-t13-first-accepted` | Pass | 0 | 1 | 61.297905s | 115.790792s | - |
| new p03_t13 first_bad_checksum | `slice52-p03-t13-first-bad-checksum` | Pass | 0 | 1 | 24.650768s | 73.997162s | - |
| new p03_t13 first_sequence_gap | `slice52-p03-t13-first-sequence-gap` | Pass | 0 | 1 | 29.276846s | 80.805517s | - |
| new p03_t13 first_accepted | `slice52-p03-t13-first-accepted` | Pass | 0 | 1 | 54.766743s | 110.028314s | - |
| new p02_t13 first_bad_checksum | `slice52-p02-t13-first-bad-checksum` | Pass | 0 | 1 | 22.635338s | 72.012531s | - |
| new p02_t13 first_sequence_gap | `slice52-p02-t13-first-sequence-gap` | Pass | 0 | 1 | 23.375818s | 71.887977s | - |
| new p02_t13 first_accepted | `slice52-p02-t13-first-accepted` | Pass | 0 | 1 | 67.95692s | 129.402906s | - |
| new p01_t13 first_bad_checksum | `slice52-p01-t13-first-bad-checksum` | Pass | 0 | 1 | 22.833637s | 82.515008s | - |
| new p01_t13 first_sequence_gap | `slice52-p01-t13-first-sequence-gap` | Pass | 0 | 1 | 26.529846s | 78.590969s | - |
| new p01_t13 first_accepted | `slice52-p01-t13-first-accepted` | Pass | 0 | 1 | 48.620228s | 101.369622s | - |
| new p00_t13 first_bad_checksum | `slice52-p00-t13-first-bad-checksum` | Pass | 0 | 1 | 22.154264s | 55.487097s | - |
| new p00_t13 first_sequence_gap | `slice52-p00-t13-first-sequence-gap` | Pass | 0 | 1 | 21.37507s | 74.152817s | - |
| new p00_t13 first_accepted | `slice52-p00-t13-first-accepted` | Pass | 0 | 1 | 22.549675s | 71.994029s | - |
| len00 single regression | `slice52-exact-len00-single` | Pass | 0 | 1 | 0.465388s | 50.66033s | - |
| len01 single regression | `slice52-exact-len01-single` | Pass | 0 | 1 | 0.382488s | 46.896041s | - |
| bad header regression | `slice52-bad-header` | Pass | 0 | 1 | 9.915994s | 57.372085s | - |
| incomplete first regression | `slice52-incomplete-first` | Pass | 0 | 1 | 10.511004s | 59.094228s | - |
| K-GJ-02 regression | `slice52-kgj02` | Pass | 0 | 1 | 33.252445s | 83.490372s | - |
| K-GJ-03 regression | `slice52-kgj03` | Pass | 0 | 1 | 26.11646s | 78.984726s | - |
| class outcome regression | `slice52-class-p00-bad-checksum` | Pass | 0 | 1 | 24.416632s | 76.544828s | - |
| p11 accepted representative | `slice52-regression-p11-t00-first-accepted` | Pass | 0 | 1 | 84.65506s | 148.877495s | - |
| p05 accepted representative | `slice52-regression-p05-t08-first-accepted` | Pass | 0 | 1 | 70.2104s | 125.535239s | - |
| p08 accepted representative | `slice52-regression-p08-t14-first-accepted` | Pass | 0 | 1 | 77.81074s | 150.55367s | - |
| p12 bad checksum solver-boundary regression | `slice52-regression-p12-t00-first-bad-checksum` | Pass | 0 | 1 | 33.049255s | 85.420078s | - |
| p12 sequence gap solver-boundary regression | `slice52-regression-p12-t00-first-sequence-gap` | Pass | 0 | 1 | 32.90108s | 85.201876s | - |
| p12 accepted solver-boundary regression | `slice52-regression-p12-t00-first-accepted` | Pass | 0 | 1 | 71.057076s | 126.328397s | - |
| slice20 representative (p20_t04 first_bad_checksum) | `slice52-slice20-representative` | Pass | 0 | 1 | 41.004803s | 92.927891s | - |
| slice21 representative (p00_t16 accepted_declared_length) | `slice52-slice21-representative` | Pass | 0 | 1 | 43.322247s | 95.186914s | - |
| slice22 representative (p01_t17 accepted_bad_version) | `slice52-slice22-representative` | Pass | 0 | 1 | 76.8749s | 134.454246s | - |
| slice23 representative (p05_t07 first_sequence_gap) | `slice52-slice23-representative` | Pass | 0 | 1 | 27.62255s | 80.344902s | - |
| slice24 representative (p01_t00 first_bad_checksum) | `slice52-slice24-representative` | Pass | 0 | 1 | 24.703928s | 77.519596s | - |
| slice25 representative (p02_t00 first_accepted) | `slice52-slice25-representative` | Pass | 0 | 1 | 55.758514s | 110.812965s | - |
| slice26 representative (class payload24 accepted) | `slice52-slice26-representative` | Pass | 0 | 1 | 137.78635s | 205.00407s | - |
| slice27 representative (p03_t00 first_accepted) | `slice52-slice27-representative` | Pass | 0 | 1 | 72.706955s | 129.613356s | - |
| slice28 representative (p04_t00 first_bad_checksum) | `slice52-slice28-representative` | Pass | 0 | 1 | 30.09995s | 86.021257s | - |
| slice29 representative (p05_t00 first_bad_checksum) | `slice52-slice29-representative` | Pass | 0 | 1 | 36.45787s | 90.799791s | - |
| slice30 representative (p06_t00 first_bad_checksum) | `slice52-slice30-representative` | Pass | 0 | 1 | 32.071556s | 87.134085s | - |
| slice31 representative (p07_t00 first_bad_checksum) | `slice52-slice31-representative` | Pass | 0 | 1 | 44.04953s | 100.0125s | - |
| slice32 representative (p08_t00 first_bad_checksum) | `slice52-slice32-representative` | Pass | 0 | 1 | 32.587975s | 108.881221s | - |
| slice33 representative (p09_t00 first_bad_checksum) | `slice52-slice33-representative` | Pass | 0 | 1 | 33.013134s | 85.30373s | - |
| slice34 representative (p10_t00 first_bad_checksum) | `slice52-slice34-representative` | Pass | 0 | 1 | 34.761505s | 85.878763s | - |
| slice35 representative (p11_t00 first_bad_checksum) | `slice52-slice35-representative` | Pass | 0 | 1 | 39.344727s | 93.73028s | - |
| slice36 representative (p12_t00 first_bad_checksum) | `slice52-slice36-representative` | Pass | 0 | 1 | 47.71191s | 92.33161s | - |
| slice37 representative (p12_t00 first_accepted) | `slice52-slice37-representative` | Pass | 0 | 1 | 178.21664s | 227.767524s | - |
| slice38 representative (p13_t00 first_bad_checksum) | `slice52-slice38-representative` | Pass | 0 | 1 | 36.923172s | 90.572641s | - |
| slice39 representative (p14_t00 first_bad_checksum) | `slice52-slice39-representative` | Pass | 0 | 1 | 35.08839s | 90.646031s | - |
| slice47 representative (p15_t00 first_bad_checksum) | `slice52-slice47-representative` | Pass | 0 | 1 | 38.125576s | 89.605218s | - |
| slice48 representative (p01_t08 first_bad_checksum) | `slice52-slice48-representative` | Pass | 0 | 1 | 23.923626s | 73.701832s | - |
| slice49 representative (p04_t14 first_bad_checksum) | `slice52-slice49-representative` | Pass | 0 | 1 | 25.863483s | 75.672131s | - |
| slice50 representative (p22_t00 first_accepted) | `slice52-slice50-representative` | Pass | 0 | 1 | 107.142006s | 164.883444s | - |
| slice51 representative (p03_t19 accepted_declared_length) | `slice52-slice51-representative` | Pass | 0 | 1 | 207.64592s | 276.545368s | - |

pass 判定は exit 0、runner verdict pass、harnesses_matched=1、failed checks 0、raw log の `VERIFICATION:- SUCCESSFUL`、Verification Time 300秒以内をすべて満たす場合だけである。shell wall には compile/loading を含むため、Verification Time と区別する。zero-match、multi-match、external stop、timeout、OOM、inconclusive、solver crash、infrastructure failure、unwinding assertion failure は Pass にしない。

## cost policy

cost spike と external timeout は新規36 childでは観測されなかった。solo rerun、control 比較、solver probe は実施せず、予防的 solver 変更もない。

default CaDiCaL を canonical とし、新規 child へ予防的な kissat は付けていない。slice52 でも kissat 等の solver 変更を全面的に禁止する。direct cargo/kani や direct `--solver` probe は auxiliary であり、coverage や canonical verdict には使わない。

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

mutation id は `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE52`。accepted record payload copy を empty slice へ変え、native oracle と `trailing::outcomes::p11_t13::first_accepted` selective Kani で検出を確認する。verdict、hash、diff artifact、post-revert rerun は `mutation-runs.jsonl`・`slice52-payload-copy-mutation.diff`・`slice52-mutation-native*.log.gz`・対象 Kani artifact を正本とする。

## lane ledger / evidence integrity

lane ledger は `slice52-lane-ledger.md`、機械照合結果は `slice52-lane-audit.json` にある。全 Kani lane について ledger verdict、JSONL row、raw log artifact SHA-256、exit artifact integer、OS/arch、開始/終了 HEAD を照合し、mismatch は 0 件である。未実行 lane は Pass にせず Missing/NotRun として残す。evidence は文字列置換や stale log から作らず、実 lane 実行の raw artifact と JSONL から機械抽出した。抽出スクリプトは `slice52-finalize.py`、入力は `formal-proof-runs.jsonl`、`mutation-runs.jsonl`、各 `.log.gz`/`.exit`/`.metadata.json` である。

## fixed-point / dirty-worktree measurement

Kani lane と native lane は measurement surface を commit 済み HEAD に固定して実行した。slice52 formal proof row の distinct target HEAD は ['36e5240b3aa0ec1a869ba408a116c9484f447836'] である。evidence/docs-only commit 後の final head は自分自身の log に埋め込めないため、「final HEAD で実行した」とは記録しない。measurement surface diff の確認結果は `slice52-measurement-surface.md` に記録する。mutation mutant だけは意図的な dirty-worktree measurement であり、baseline/revert/mutant を混同しない。mutation 以外で dirty measurement と記録された row: ['slice52-postrevert-p11-t13-first-accepted']。

## 環境と直列性

各 Kani lane は `KANI_JOBS=1` で実行した。全 lane を serial（KANI_JOBS=1・同時1 stream）で実行した。freeze 時の WSL precheck では audio-lens 側の別 Kani lane（al-media、unwind=16）が稼働していたが、16 cores・available memory 約29 GiB であり、本 slice の lane は serial のまま Verification Time 300 秒以内で完走した。各 artifact の `.process.jsonl.gz` に process tree、sampled RSS、external timeout の有無を残した。sampled RSS は exact peak ではない。slice52 lane の最大 sampled tree RSS は 6332436 KiB、最大 sampled CBMC RSS は 4167232 KiB だった。runner observability（内蔵 peak memory、詳細 cause classifier）は lease 外残件である。

## 残件

- K-GJ-01 全域は Required / NotRun。T=1〜T=12・T=14 未満側の short-tail 大半と T=16〜T=18 の header-only 残り、T=20〜T=24 の second-frame 領域に残余 parent がある。T=13 系列は本 slice で完結（全件 Pass 時）、T=19 系列は slice51（PR #984、merge 済み）、T=0 系列は slice50（PR #981、merge 済み）、T=14 系列は slice49（PR #980、merge 済み）、T=8 系列は slice48（PR #979、merge 済み）、T=15 系列は slice34 で完結済み。
- 12 parent は medium cost risk であり、300秒境界近傍または timeout が出た場合の再発リスクは actual verdict に従って残る。
- slice37 で採用済みの p12_t00 accepted kissat は solver-specific cost への既存依存であり、slice52 では変更していない。
- coverage baseline は merge 後の slice51 merged coverage（581 rows・289 Pass / 292 Required-or-NotRun / 0 Fail）で再計上済み。target audit の freeze 記録は同 base 52e8bcc8 のものとして保持する。
- cost 支配因は未確定であり、runner の solver 入口、cause classifier、exact peak memory 計測は lease 外の整備残件である。
- docs index は Coordinator が統合時に整備する。
- 全域 Sync Commit は K-GJ-01 が全域 Pass しない限り更新しない。

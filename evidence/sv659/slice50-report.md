# slice50 report — K-GJ-01 gateway replay proof decomposition (T=0 series completion)

生成時刻: 2026-12-11T07:27:30.656214Z

## 対象と保証範囲

slice50 では、fixed-length short-tail の7 parent `trailing::p22::t00`（n=42）、`trailing::p21::t00`（n=41）、`trailing::p20::t00`（n=40）、`trailing::p19::t00`（n=39）、`trailing::p18::t00`（n=38）、`trailing::p17::t00`（n=37）、`trailing::p16::t00`（n=36）（いずれも medium cost risk）を、既存 `short_tail_outcomes!` macro invocation の追加だけで first outcome shard へ coverage-preserving に分解した。両端を含む T=0 系列（P00〜P24）の残り全件であり、本 slice の21 child がすべて Pass すれば T=0 系列は slice34 の T=15 系列、slice48 の T=8 系列、slice49 の T=14 系列に続く完結系列となる（P23 は直接 Pass、P24 は分解済み）。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。solver attribute、solver 導入、runner solver 入口変更はない。

slice48（PR #979、T=8 系列）と slice49（PR #980、T=14 系列）は merge 済みであり、本 slice はその merge head ec608f13 を base として lane を実行した。対象 parent は重複しない。coverage baseline は slice49 merged coverage（543行・240 Pass / 303 Required-or-NotRun / 0 Fail）をそのまま引き継ぐ。

K-GJ-01 全域、44 byte 超、cap 近傍、allocation failure、file/FS/recovery、Authorization/Recovery、製品全体保証、全域 Sync Commit はこの slice の保証範囲外である。今回の保証は固定長入力の short-tail outcome shard と selective regression に限る。

## verdict 要約

- 新規21 child: 21 Pass / 0 Fail / 0 NotRun-or-Missing。
- coverage accounting: 557 rows・261 Pass / 296 Required-or-NotRun / 0 Fail（全件 Pass 時の期待は557 rows・261 Pass / 296 Required-or-NotRun / 0 Fail）。
- mutation: killed（native detected=yes, Kani detected=yes, byte_equal=yes, post native exit=0, post Kani=passed）。
- production `journal.rs` 恒久 diff: なし。mutation 用の一時 diff だけを使い、byte-exact revert を確認対象とする。
- regression missing: 0、regression non-Pass: 0。
- lane ledger と raw log/exit artifact の機械一致 mismatch: 0。

## coverage accounting

baseline は merge 後の main coverage、すなわち slice49 coverage audit の merged coverage 543 rows・240 Pass / 303 Required-or-NotRun / 0 Fail（PR #980 取込済み）を直接使う。slice50 の対象選定と freeze は同 base ec608f13 で実施した。旧値 539行・234 Pass / 305 Required-or-NotRun / 0 Fail は pre-#979 基準の値であり、本 merge 後の値ではない。新たな historical artifact correction はない。

親7行を外し子21行を加える。actual verdict に従う merged coverage は 557 rows・261 Pass / 296 Required-or-NotRun / 0 Fail で、short-tail Required/NotRun は 213 件である。親/子/diagnostic run、solo rerun、control、solver probe、mutation run は coverage に二重計上しない。

## Kani lane

| lane | receipt | verdict | exit | matched | Verification Time | shell wall | cause |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| new p22_t00 first_bad_checksum | `slice50-p22-t00-first-bad-checksum` | Pass | 0 | 1 | 42.97951s | 122.122457s | - |
| new p22_t00 first_sequence_gap | `slice50-p22-t00-first-sequence-gap` | Pass | 0 | 1 | 44.301884s | 96.018223s | - |
| new p22_t00 first_accepted | `slice50-p22-t00-first-accepted` | Pass | 0 | 1 | 107.99617s | 164.704024s | - |
| new p21_t00 first_bad_checksum | `slice50-p21-t00-first-bad-checksum` | Pass | 0 | 1 | 43.781708s | 95.492026s | - |
| new p21_t00 first_sequence_gap | `slice50-p21-t00-first-sequence-gap` | Pass | 0 | 1 | 43.248466s | 95.070437s | - |
| new p21_t00 first_accepted | `slice50-p21-t00-first-accepted` | Pass | 0 | 1 | 149.65138s | 209.577907s | - |
| new p20_t00 first_bad_checksum | `slice50-p20-t00-first-bad-checksum` | Pass | 0 | 1 | 42.451797s | 94.59975s | - |
| new p20_t00 first_sequence_gap | `slice50-p20-t00-first-sequence-gap` | Pass | 0 | 1 | 42.1699s | 93.964733s | - |
| new p20_t00 first_accepted | `slice50-p20-t00-first-accepted` | Pass | 0 | 1 | 117.35277s | 184.106462s | - |
| new p19_t00 first_bad_checksum | `slice50-p19-t00-first-bad-checksum` | Pass | 0 | 1 | 45.717876s | 97.259059s | - |
| new p19_t00 first_sequence_gap | `slice50-p19-t00-first-sequence-gap` | Pass | 0 | 1 | 44.208168s | 95.818805s | - |
| new p19_t00 first_accepted | `slice50-p19-t00-first-accepted` | Pass | 0 | 1 | 106.94453s | 162.154487s | - |
| new p18_t00 first_bad_checksum | `slice50-p18-t00-first-bad-checksum` | Pass | 0 | 1 | 42.698906s | 93.267542s | - |
| new p18_t00 first_sequence_gap | `slice50-p18-t00-first-sequence-gap` | Pass | 0 | 1 | 42.0967s | 92.020028s | - |
| new p18_t00 first_accepted | `slice50-p18-t00-first-accepted` | Pass | 0 | 1 | 94.53873s | 150.220812s | - |
| new p17_t00 first_bad_checksum | `slice50-p17-t00-first-bad-checksum` | Pass | 0 | 1 | 40.26884s | 91.28369s | - |
| new p17_t00 first_sequence_gap | `slice50-p17-t00-first-sequence-gap` | Pass | 0 | 1 | 40.77704s | 92.440515s | - |
| new p17_t00 first_accepted | `slice50-p17-t00-first-accepted` | Pass | 0 | 1 | 105.08873s | 161.065385s | - |
| new p16_t00 first_bad_checksum | `slice50-p16-t00-first-bad-checksum` | Pass | 0 | 1 | 38.421547s | 91.130194s | - |
| new p16_t00 first_sequence_gap | `slice50-p16-t00-first-sequence-gap` | Pass | 0 | 1 | 37.9133s | 89.232373s | - |
| new p16_t00 first_accepted | `slice50-p16-t00-first-accepted` | Pass | 0 | 1 | 87.69899s | 141.644842s | - |
| len00 single regression | `slice50-exact-len00-single` | Pass | 0 | 1 | 0.403873s | 48.630123s | - |
| len01 single regression | `slice50-exact-len01-single` | Pass | 0 | 1 | 0.408933s | 47.290737s | - |
| bad header regression | `slice50-bad-header` | Pass | 0 | 1 | 10.35116s | 58.154036s | - |
| incomplete first regression | `slice50-incomplete-first` | Pass | 0 | 1 | 10.312299s | 58.664186s | - |
| K-GJ-02 regression | `slice50-kgj02` | Pass | 0 | 1 | 32.55402s | 81.780364s | - |
| K-GJ-03 regression | `slice50-kgj03` | Pass | 0 | 1 | 24.131481s | 72.832662s | - |
| class outcome regression | `slice50-class-p00-bad-checksum` | Pass | 0 | 1 | 25.056787s | 73.703282s | - |
| p11 accepted representative | `slice50-regression-p11-t00-first-accepted` | Pass | 0 | 1 | 88.54689s | 145.739983s | - |
| p05 accepted representative | `slice50-regression-p05-t08-first-accepted` | Pass | 0 | 1 | 61.77393s | 114.910093s | - |
| p08 accepted representative | `slice50-regression-p08-t14-first-accepted` | Pass | 0 | 1 | 75.48784s | 129.991206s | - |
| p12 bad checksum solver-boundary regression | `slice50-regression-p12-t00-first-bad-checksum` | Pass | 0 | 1 | 33.72186s | 85.836669s | - |
| p12 sequence gap solver-boundary regression | `slice50-regression-p12-t00-first-sequence-gap` | Pass | 0 | 1 | 34.22174s | 86.259615s | - |
| p12 accepted solver-boundary regression | `slice50-regression-p12-t00-first-accepted` | Pass | 0 | 1 | 74.0852s | 128.666297s | - |
| slice20 representative (p20_t04 first_bad_checksum) | `slice50-slice20-representative` | Pass | 0 | 1 | 42.137657s | 95.419554s | - |
| slice21 representative (p00_t16 accepted_declared_length) | `slice50-slice21-representative` | Pass | 0 | 1 | 42.753063s | 93.367743s | - |
| slice22 representative (p01_t17 accepted_bad_version) | `slice50-slice22-representative` | Pass | 0 | 1 | 76.95527s | 129.449017s | - |
| slice23 representative (p05_t07 first_sequence_gap) | `slice50-slice23-representative` | Pass | 0 | 1 | 27.030212s | 76.578911s | - |
| slice24 representative (p01_t00 first_bad_checksum) | `slice50-slice24-representative` | Pass | 0 | 1 | 24.319412s | 73.869315s | - |
| slice25 representative (p02_t00 first_accepted) | `slice50-slice25-representative` | Pass | 0 | 1 | 88.901215s | 154.087648s | - |
| slice26 representative (class payload24 accepted) | `slice50-slice26-representative` | Pass | 0 | 1 | 134.09671s | 195.014421s | - |
| slice27 representative (p03_t00 first_accepted) | `slice50-slice27-representative` | Pass | 0 | 1 | 72.95503s | 127.256154s | - |
| slice28 representative (p04_t00 first_bad_checksum) | `slice50-slice28-representative` | Pass | 0 | 1 | 25.873177s | 75.552734s | - |
| slice29 representative (p05_t00 first_bad_checksum) | `slice50-slice29-representative` | Pass | 0 | 1 | 44.140015s | 95.8106s | - |
| slice30 representative (p06_t00 first_bad_checksum) | `slice50-slice30-representative` | Pass | 0 | 1 | 27.662888s | 77.366383s | - |
| slice31 representative (p07_t00 first_bad_checksum) | `slice50-slice31-representative` | Pass | 0 | 1 | 29.44602s | 78.84271s | - |
| slice32 representative (p08_t00 first_bad_checksum) | `slice50-slice32-representative` | Pass | 0 | 1 | 29.107944s | 78.692276s | - |
| slice33 representative (p09_t00 first_bad_checksum) | `slice50-slice33-representative` | Pass | 0 | 1 | 30.194792s | 80.132419s | - |
| slice34 representative (p10_t00 first_bad_checksum) | `slice50-slice34-representative` | Pass | 0 | 1 | 30.683989s | 80.001325s | - |
| slice35 representative (p11_t00 first_bad_checksum) | `slice50-slice35-representative` | Pass | 0 | 1 | 31.88225s | 81.780344s | - |
| slice36 representative (p12_t00 first_bad_checksum) | `slice50-slice36-representative` | Pass | 0 | 1 | 33.18701s | 66.803761s | - |
| slice37 representative (p12_t00 first_accepted) | `slice50-slice37-representative` | Pass | 0 | 1 | 69.72686s | 106.404026s | - |
| slice38 representative (p13_t00 first_bad_checksum) | `slice50-slice38-representative` | Pass | 0 | 1 | 34.414143s | 83.801058s | - |
| slice39 representative (p14_t00 first_bad_checksum) | `slice50-slice39-representative` | Pass | 0 | 1 | 34.768475s | 85.151544s | - |
| slice47 representative (p15_t00 first_bad_checksum) | `slice50-slice47-representative` | Pass | 0 | 1 | 35.42264s | 84.680065s | - |
| slice48 representative (p01_t08 first_bad_checksum) | `slice50-slice48-representative` | Pass | 0 | 1 | 23.271408s | 72.118326s | - |
| slice49 representative (p04_t14 first_bad_checksum) | `slice50-slice49-representative` | Pass | 0 | 1 | 24.798452s | 73.348492s | - |

pass 判定は exit 0、runner verdict pass、harnesses_matched=1、failed checks 0、raw log の `VERIFICATION:- SUCCESSFUL`、Verification Time 300秒以内をすべて満たす場合だけである。shell wall には compile/loading を含むため、Verification Time と区別する。zero-match、multi-match、external stop、timeout、OOM、inconclusive、solver crash、infrastructure failure、unwinding assertion failure は Pass にしない。

## cost policy

cost spike と external timeout は新規21 childでは観測されなかった。solo rerun、control 比較、solver probe は実施せず、予防的 solver 変更もない。

default CaDiCaL を canonical とし、新規 child へ予防的な kissat は付けていない。slice50 でも kissat 等の solver 変更を全面的に禁止する。direct cargo/kani や direct `--solver` probe は auxiliary であり、coverage や canonical verdict には使わない。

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

mutation id は `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE50`。accepted record payload copy を empty slice へ変え、native oracle と `trailing::outcomes::p22_t00::first_accepted` selective Kani で検出を確認する。verdict、hash、diff artifact、post-revert rerun は `mutation-runs.jsonl`・`slice50-payload-copy-mutation.diff`・`slice50-mutation-native*.log.gz`・対象 Kani artifact を正本とする。

## lane ledger / evidence integrity

lane ledger は `slice50-lane-ledger.md`、機械照合結果は `slice50-lane-audit.json` にある。全 Kani lane について ledger verdict、JSONL row、raw log artifact SHA-256、exit artifact integer、OS/arch、開始/終了 HEAD を照合し、mismatch は 0 件である。未実行 lane は Pass にせず Missing/NotRun として残す。evidence は文字列置換や stale log から作らず、実 lane 実行の raw artifact と JSONL から機械抽出した。抽出スクリプトは `slice50-finalize.py`、入力は `formal-proof-runs.jsonl`、`mutation-runs.jsonl`、各 `.log.gz`/`.exit`/`.metadata.json` である。

## fixed-point / dirty-worktree measurement

Kani lane と native lane は measurement surface を commit 済み HEAD に固定して実行した。slice50 formal proof row の distinct target HEAD は ['93a4a6e904e4a82312f430e259015772ede45f32'] である。evidence/docs-only commit 後の final head は自分自身の log に埋め込めないため、「final HEAD で実行した」とは記録しない。measurement surface diff の確認結果は `slice50-measurement-surface.md` に記録する。mutation mutant だけは意図的な dirty-worktree measurement であり、baseline/revert/mutant を混同しない。mutation 以外で dirty measurement と記録された row: ['slice50-postrevert-p22-t00-first-accepted']。

## 環境と直列性

各 Kani lane は `KANI_JOBS=1` で実行した。初回 run では最大2 stream の並列で開始し、external timeout を観測した以降の残 lane と rerun は serial で実行した。全 lane を serial（KANI_JOBS=1・同時1 stream）で実行した。実行前の WSL memory 観測は `slice50-wsl-precheck.txt`、regression 束の観測は `slice50-wsl-regression-precheck.txt` にある（初回 run 時点の記録）。いずれも available memory は約28〜29 GiB で、memory-heavy CBMC/Kani process はなかった。各 artifact の `.process.jsonl.gz` に process tree、sampled RSS、external timeout の有無を残した。sampled RSS は exact peak ではない。slice50 lane の最大 sampled tree RSS は 5952604 KiB、最大 sampled CBMC RSS は 3639420 KiB だった。runner observability（内蔵 peak memory、詳細 cause classifier）は lease 外残件である。

## 残件

- K-GJ-01 全域は Required / NotRun。T=1〜T=13 の大半と T=16〜T=24 の header-only/second-frame 領域に残余 parent がある。T=0 系列は本 slice で完結、T=14 系列は slice49（PR #980、merge 済み）、T=8 系列は slice48（PR #979、merge 済み）、T=15 系列は slice34 で完結済み。
- 7 parent は medium cost risk であり、300秒境界近傍または timeout が出た場合の再発リスクは actual verdict に従って残る。
- slice37 で採用済みの p12_t00 accepted kissat は solver-specific cost への既存依存であり、slice50 では変更していない。
- coverage baseline は merge 後の slice49 merged coverage（543 rows・240 Pass / 303 Required-or-NotRun / 0 Fail）で再計上済み。target audit の freeze 記録は同 base ec608f13 のものとして保持する。
- cost 支配因は未確定であり、runner の solver 入口、cause classifier、exact peak memory 計測は lease 外の整備残件である。
- docs index は Coordinator が統合時に整備する。
- 全域 Sync Commit は K-GJ-01 が全域 Pass しない限り更新しない。

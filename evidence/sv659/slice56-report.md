# slice56 report — K-GJ-01 gateway replay proof decomposition (T=9 series completion)

生成時刻: 2026-12-12T14:10:28.534622Z

## 対象と保証範囲

slice56 では、fixed-length short-tail（`T < 16`）の16 parent `trailing::p15::t09`（n=44）から `trailing::p00::t09`（n=29）まで全16件（いずれも medium cost risk）を、既存 `short_tail_outcomes!` macro invocation の追加だけで first outcome shard へ coverage-preserving に分解した。T=9 系列（P00〜P15）の残り全件であり、分解・直接 Pass 済みの parent はない。本 slice の48 child がすべて Pass すれば T=9 系列は slice34 の T=15 系列、slice48 の T=8 系列、slice49 の T=14 系列、slice50 の T=0 系列、slice51 の T=19 header-only 系列、slice52 の T=13 系列、slice53 の T=12 系列、slice54 の T=11 系列、slice55 の T=10 系列に続く完結系列となる。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。solver attribute、solver 導入、runner solver 入口変更はない。

slice55（PR #989、T=10 系列）は merge 済みであり、本 slice は merge 後の origin/main 48a1328b を直接 base として lane を実行した。対象 parent は重複しない。coverage baseline は slice55 coverage audit の merged coverage（689行・451 Pass / 238 Required-or-NotRun / 0 Fail、PR #989 時点）をそのまま引き継ぐ。

K-GJ-01 全域、44 byte 超、cap 近傍、allocation failure、file/FS/recovery、Authorization/Recovery、製品全体保証、全域 Sync Commit はこの slice の保証範囲外である。今回の保証は固定長入力の short-tail outcome shard と selective regression に限る。

## verdict 要約

- 新規48 child: 48 Pass / 0 Fail / 0 NotRun-or-Missing。
- coverage accounting: 721 rows・499 Pass / 222 Required-or-NotRun / 0 Fail（全件 Pass 時の期待は721 rows・499 Pass / 222 Required-or-NotRun / 0 Fail）。
- mutation: killed（native detected=yes, Kani detected=yes, byte_equal=yes, post native exit=0, post Kani=passed）。
- production `journal.rs` 恒久 diff: なし。mutation 用の一時 diff だけを使い、byte-exact revert を確認対象とする。
- regression missing: 0、regression non-Pass: 0。
- lane ledger と raw log/exit artifact の機械一致 mismatch: 0。

## coverage accounting

baseline は slice55 coverage audit の merged coverage 689 rows・451 Pass / 238 Required-or-NotRun / 0 Fail（PR #989 時点）を直接使う。slice56 の対象選定と freeze は merge 済み origin/main 48a1328b で実施した。新たな historical artifact correction はない。

親16行を外し子48行を加える。actual verdict に従う merged coverage は 721 rows・499 Pass / 222 Required-or-NotRun / 0 Fail で、short-tail Required/NotRun は 143 件、header-only（T16〜T19 fixed-length parent）Required/NotRun は 20 件である。親/子/diagnostic run、solo rerun、control、solver probe、mutation run は coverage に二重計上しない。

## Kani lane

| lane | receipt | verdict | exit | matched | Verification Time | shell wall | cause |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| new p15_t09 first_bad_checksum | `slice56-p15-t09-first-bad-checksum` | Pass | 0 | 1 | 54.876015s | 144.201921s | - |
| new p15_t09 first_sequence_gap | `slice56-p15-t09-first-sequence-gap` | Pass | 0 | 1 | 49.161293s | 124.296583s | - |
| new p15_t09 first_accepted | `slice56-p15-t09-first-accepted` | Pass | 0 | 1 | 112.25309s | 191.421979s | - |
| new p14_t09 first_bad_checksum | `slice56-p14-t09-first-bad-checksum` | Pass | 0 | 1 | 36.481678s | 93.213253s | - |
| new p14_t09 first_sequence_gap | `slice56-p14-t09-first-sequence-gap` | Pass | 0 | 1 | 41.820477s | 97.994084s | - |
| new p14_t09 first_accepted | `slice56-p14-t09-first-accepted` | Pass | 0 | 1 | 94.95533s | 158.53448s | - |
| new p13_t09 first_bad_checksum | `slice56-p13-t09-first-bad-checksum` | Pass | 0 | 1 | 35.724567s | 92.798942s | - |
| new p13_t09 first_sequence_gap | `slice56-p13-t09-first-sequence-gap` | Pass | 0 | 1 | 48.17919s | 106.295932s | - |
| new p13_t09 first_accepted | `slice56-p13-t09-first-accepted` | Pass | 0 | 1 | 124.985855s | 226.496366s | - |
| new p12_t09 first_bad_checksum | `slice56-p12-t09-first-bad-checksum` | Pass | 0 | 1 | 45.32141s | 121.93591s | - |
| new p12_t09 first_sequence_gap | `slice56-p12-t09-first-sequence-gap` | Pass | 0 | 1 | 42.743557s | 109.976358s | - |
| new p12_t09 first_accepted | `slice56-p12-t09-first-accepted` | Pass | 0 | 1 | 88.42338s | 159.326248s | - |
| new p11_t09 first_bad_checksum | `slice56-p11-t09-first-bad-checksum` | Pass | 0 | 1 | 32.052856s | 87.120754s | - |
| new p11_t09 first_sequence_gap | `slice56-p11-t09-first-sequence-gap` | Pass | 0 | 1 | 46.42622s | 102.40737s | - |
| new p11_t09 first_accepted | `slice56-p11-t09-first-accepted` | Pass | 0 | 1 | 157.72745s | 314.605887s | - |
| new p10_t09 first_bad_checksum | `slice56-p10-t09-first-bad-checksum` | Pass | 0 | 1 | 40.804985s | 110.002898s | - |
| new p10_t09 first_sequence_gap | `slice56-p10-t09-first-sequence-gap` | Pass | 0 | 1 | 60.12469s | 120.179809s | - |
| new p10_t09 first_accepted | `slice56-p10-t09-first-accepted` | Pass | 0 | 1 | 74.17127s | 139.673833s | - |
| new p09_t09 first_bad_checksum | `slice56-p09-t09-first-bad-checksum` | Pass | 0 | 1 | 37.68617s | 99.790939s | - |
| new p09_t09 first_sequence_gap | `slice56-p09-t09-first-sequence-gap` | Pass | 0 | 1 | 36.95457s | 95.388599s | - |
| new p09_t09 first_accepted | `slice56-p09-t09-first-accepted` | Pass | 0 | 1 | 79.133514s | 141.111938s | - |
| new p08_t09 first_bad_checksum | `slice56-p08-t09-first-bad-checksum` | Pass | 0 | 1 | 28.590168s | 80.736415s | - |
| new p08_t09 first_sequence_gap | `slice56-p08-t09-first-sequence-gap` | Pass | 0 | 1 | 29.186768s | 80.166849s | - |
| new p08_t09 first_accepted | `slice56-p08-t09-first-accepted` | Pass | 0 | 1 | 68.10553s | 123.893923s | - |
| new p07_t09 first_bad_checksum | `slice56-p07-t09-first-bad-checksum` | Pass | 0 | 1 | 28.196463s | 78.595807s | - |
| new p07_t09 first_sequence_gap | `slice56-p07-t09-first-sequence-gap` | Pass | 0 | 1 | 31.181017s | 82.567689s | - |
| new p07_t09 first_accepted | `slice56-p07-t09-first-accepted` | Pass | 0 | 1 | 126.90628s | 235.609154s | - |
| new p06_t09 first_bad_checksum | `slice56-p06-t09-first-bad-checksum` | Pass | 0 | 1 | 28.97066s | 111.441669s | - |
| new p06_t09 first_sequence_gap | `slice56-p06-t09-first-sequence-gap` | Pass | 0 | 1 | 38.548046s | 110.617572s | - |
| new p06_t09 first_accepted | `slice56-p06-t09-first-accepted` | Pass | 0 | 1 | 62.97087s | 117.245516s | - |
| new p05_t09 first_bad_checksum | `slice56-p05-t09-first-bad-checksum` | Pass | 0 | 1 | 27.340282s | 78.209899s | - |
| new p05_t09 first_sequence_gap | `slice56-p05-t09-first-sequence-gap` | Pass | 0 | 1 | 53.93433s | 107.69889s | - |
| new p05_t09 first_accepted | `slice56-p05-t09-first-accepted` | Pass | 0 | 1 | 63.280262s | 194.422495s | - |
| new p04_t09 first_bad_checksum | `slice56-p04-t09-first-bad-checksum` | Pass | 0 | 1 | 25.02093s | 75.825524s | - |
| new p04_t09 first_sequence_gap | `slice56-p04-t09-first-sequence-gap` | Pass | 0 | 1 | 25.436665s | 80.556843s | - |
| new p04_t09 first_accepted | `slice56-p04-t09-first-accepted` | Pass | 0 | 1 | 71.50278s | 127.28064s | - |
| new p03_t09 first_bad_checksum | `slice56-p03-t09-first-bad-checksum` | Pass | 0 | 1 | 24.127956s | 75.036422s | - |
| new p03_t09 first_sequence_gap | `slice56-p03-t09-first-sequence-gap` | Pass | 0 | 1 | 48.46909s | 101.740199s | - |
| new p03_t09 first_accepted | `slice56-p03-t09-first-accepted` | Pass | 0 | 1 | 72.47141s | 162.27864s | - |
| new p02_t09 first_bad_checksum | `slice56-p02-t09-first-bad-checksum` | Pass | 0 | 1 | 27.861023s | 93.725551s | - |
| new p02_t09 first_sequence_gap | `slice56-p02-t09-first-sequence-gap` | Pass | 0 | 1 | 31.039484s | 94.264965s | - |
| new p02_t09 first_accepted | `slice56-p02-t09-first-accepted` | Pass | 0 | 1 | 69.35378s | 133.9237s | - |
| new p01_t09 first_bad_checksum | `slice56-p01-t09-first-bad-checksum` | Pass | 0 | 1 | 26.164051s | 83.381171s | - |
| new p01_t09 first_sequence_gap | `slice56-p01-t09-first-sequence-gap` | Pass | 0 | 1 | 25.270113s | 80.149651s | - |
| new p01_t09 first_accepted | `slice56-p01-t09-first-accepted` | Pass | 0 | 1 | 49.74252s | 107.861925s | - |
| new p00_t09 first_bad_checksum | `slice56-p00-t09-first-bad-checksum` | Pass | 0 | 1 | 28.969324s | 89.926023s | - |
| new p00_t09 first_sequence_gap | `slice56-p00-t09-first-sequence-gap` | Pass | 0 | 1 | 22.28442s | 81.676295s | - |
| new p00_t09 first_accepted | `slice56-p00-t09-first-accepted` | Pass | 0 | 1 | 21.56083s | 72.553928s | - |
| len00 single regression | `slice56-exact-len00-single` | Pass | 0 | 1 | 0.431822s | 48.11257s | - |
| len01 single regression | `slice56-exact-len01-single` | Pass | 0 | 1 | 0.436007s | 53.873557s | - |
| bad header regression | `slice56-bad-header` | Pass | 0 | 1 | 30.558231s | 153.60482s | - |
| incomplete first regression | `slice56-incomplete-first` | Pass | 0 | 1 | 13.539592s | 105.254818s | - |
| K-GJ-02 regression | `slice56-kgj02` | Pass | 0 | 1 | 38.37438s | 97.351265s | - |
| K-GJ-03 regression | `slice56-kgj03` | Pass | 0 | 1 | 23.079546s | 80.93022s | - |
| class outcome regression | `slice56-class-p00-bad-checksum` | Pass | 0 | 1 | 24.570076s | 73.949677s | - |
| p11 accepted representative | `slice56-regression-p11-t00-first-accepted` | Pass | 0 | 1 | 72.562645s | 128.085416s | - |
| p05 accepted representative | `slice56-regression-p05-t08-first-accepted` | Pass | 0 | 1 | 56.01766s | 109.379122s | - |
| p08 accepted representative | `slice56-regression-p08-t14-first-accepted` | Pass | 0 | 1 | 79.14533s | 140.301177s | - |
| p12 bad checksum solver-boundary regression | `slice56-regression-p12-t00-first-bad-checksum` | Pass | 0 | 1 | 40.885895s | 113.183628s | - |
| p12 sequence gap solver-boundary regression | `slice56-regression-p12-t00-first-sequence-gap` | Pass | 0 | 1 | 41.294132s | 105.638062s | - |
| p12 accepted solver-boundary regression | `slice56-regression-p12-t00-first-accepted` | Pass | 0 | 1 | 88.04828s | 153.678221s | - |
| slice20 representative (p20_t04 first_bad_checksum) | `slice56-slice20-representative` | Pass | 0 | 1 | 41.426888s | 102.361009s | - |
| slice21 representative (p00_t16 accepted_declared_length) | `slice56-slice21-representative` | Pass | 0 | 1 | 41.53492s | 95.766543s | - |
| slice22 representative (p01_t17 accepted_bad_version) | `slice56-slice22-representative` | Pass | 0 | 1 | 74.07123s | 129.757253s | - |
| slice23 representative (p05_t07 first_sequence_gap) | `slice56-slice23-representative` | Pass | 0 | 1 | 26.174995s | 76.981909s | - |
| slice24 representative (p01_t00 first_bad_checksum) | `slice56-slice24-representative` | Pass | 0 | 1 | 24.237331s | 74.144702s | - |
| slice25 representative (p02_t00 first_accepted) | `slice56-slice25-representative` | Pass | 0 | 1 | 56.9864s | 116.468163s | - |
| slice26 representative (class payload24 accepted) | `slice56-slice26-representative` | Pass | 0 | 1 | 127.832146s | 190.443486s | - |
| slice27 representative (p03_t00 first_accepted) | `slice56-slice27-representative` | Pass | 0 | 1 | 67.73648s | 122.376801s | - |
| slice28 representative (p04_t00 first_bad_checksum) | `slice56-slice28-representative` | Pass | 0 | 1 | 23.921663s | 73.824763s | - |
| slice29 representative (p05_t00 first_bad_checksum) | `slice56-slice29-representative` | Pass | 0 | 1 | 26.559748s | 76.333937s | - |
| slice30 representative (p06_t00 first_bad_checksum) | `slice56-slice30-representative` | Pass | 0 | 1 | 26.41766s | 75.476293s | - |
| slice31 representative (p07_t00 first_bad_checksum) | `slice56-slice31-representative` | Pass | 0 | 1 | 35.613106s | 85.865128s | - |
| slice32 representative (p08_t00 first_bad_checksum) | `slice56-slice32-representative` | Pass | 0 | 1 | 29.83213s | 208.742552s | - |
| slice33 representative (p09_t00 first_bad_checksum) | `slice56-slice33-representative` | Pass | 0 | 1 | 34.32562s | 87.636055s | - |
| slice34 representative (p10_t00 first_bad_checksum) | `slice56-slice34-representative` | Pass | 0 | 1 | 38.715996s | 102.493271s | - |
| slice35 representative (p11_t00 first_bad_checksum) | `slice56-slice35-representative` | Pass | 0 | 1 | 38.41084s | 99.634969s | - |
| slice36 representative (p12_t00 first_bad_checksum) | `slice56-slice36-representative` | Pass | 0 | 1 | 37.733078s | 81.133066s | - |
| slice37 representative (p12_t00 first_accepted) | `slice56-slice37-representative` | Pass | 0 | 1 | 85.888374s | 132.232922s | - |
| slice38 representative (p13_t00 first_bad_checksum) | `slice56-slice38-representative` | Pass | 0 | 1 | 39.720997s | 94.993012s | - |
| slice39 representative (p14_t00 first_bad_checksum) | `slice56-slice39-representative` | Pass | 0 | 1 | 39.691925s | 116.713223s | - |
| slice47 representative (p15_t00 first_bad_checksum) | `slice56-slice47-representative` | Pass | 0 | 1 | 146.31941s | 241.736957s | - |
| slice48 representative (p01_t08 first_bad_checksum) | `slice56-slice48-representative` | Pass | 0 | 1 | 23.62694s | 74.742351s | - |
| slice49 representative (p04_t14 first_bad_checksum) | `slice56-slice49-representative` | Pass | 0 | 1 | 29.265976s | 89.929957s | - |
| slice50 representative (p22_t00 first_accepted) | `slice56-slice50-representative` | Pass | 0 | 1 | 131.37811s | 204.64286s | - |
| slice51 representative (p03_t19 accepted_declared_length) | `slice56-slice51-representative` | Pass | 0 | 1 | 156.9889s | 238.515706s | - |
| slice52 representative (p11_t13 first_accepted) | `slice56-slice52-representative` | Pass | 0 | 1 | 134.22577s | 221.449718s | - |
| slice53 representative (p12_t12 first_accepted) | `slice56-slice53-representative` | Pass | 0 | 1 | 91.873375s | 168.820456s | - |
| slice54 representative (p13_t11 first_accepted) | `slice56-slice54-representative` | Pass | 0 | 1 | 82.6333s | 148.821581s | - |
| slice55 representative (p14_t10 first_accepted) | `slice56-slice55-representative` | Pass | 0 | 1 | 82.602s | 143.686314s | - |

pass 判定は exit 0、runner verdict pass、harnesses_matched=1、failed checks 0、raw log の `VERIFICATION:- SUCCESSFUL`、Verification Time 300秒以内をすべて満たす場合だけである。shell wall には compile/loading を含むため、Verification Time と区別する。zero-match、multi-match、external stop、timeout、OOM、inconclusive、solver crash、infrastructure failure、unwinding assertion failure は Pass にしない。

## cost policy

cost spike と external timeout は新規48 childでは観測されなかった。solo rerun、control 比較、solver probe は実施せず、予防的 solver 変更もない。

default CaDiCaL を canonical とし、新規 child へ予防的な kissat は付けていない。slice56 でも kissat 等の solver 変更を全面的に禁止する。direct cargo/kani や direct `--solver` probe は auxiliary であり、coverage や canonical verdict には使わない。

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

mutation id は `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE56`。accepted record payload copy を empty slice へ変え、native oracle と `trailing::outcomes::p15_t09::first_accepted` selective Kani で検出を確認する。verdict、hash、diff artifact、post-revert rerun は `mutation-runs.jsonl`・`slice56-payload-copy-mutation.diff`・`slice56-mutation-native*.log.gz`・対象 Kani artifact を正本とする。

## lane ledger / evidence integrity

lane ledger は `slice56-lane-ledger.md`、機械照合結果は `slice56-lane-audit.json` にある。全 Kani lane について ledger verdict、JSONL row、raw log artifact SHA-256、exit artifact integer、OS/arch、開始/終了 HEAD を照合し、mismatch は 0 件である。未実行 lane は Pass にせず Missing/NotRun として残す。evidence は文字列置換や stale log から作らず、実 lane 実行の raw artifact と JSONL から機械抽出した。抽出スクリプトは `slice56-finalize.py`、入力は `formal-proof-runs.jsonl`、`mutation-runs.jsonl`、各 `.log.gz`/`.exit`/`.metadata.json` である。

## fixed-point / dirty-worktree measurement

Kani lane と native lane は measurement surface を commit 済み HEAD に固定して実行した。slice56 formal proof row の distinct target HEAD は ['2d586987b0943d93fd2704649b01b69b38a419d2'] である。evidence/docs-only commit 後の final head は自分自身の log に埋め込めないため、「final HEAD で実行した」とは記録しない。measurement surface diff の確認結果は `slice56-measurement-surface.md` に記録する。mutation mutant だけは意図的な dirty-worktree measurement であり、baseline/revert/mutant を混同しない。mutation 以外で dirty measurement と記録された row: ['slice56-postrevert-p15-t09-first-accepted']。

## 環境と直列性

各 Kani lane は `KANI_JOBS=1` で実行した。全 lane を serial（KANI_JOBS=1・同時1 stream）で実行した。freeze 時の WSL precheck（`slice56-wsl-precheck.txt`）では別リポジトリ audio-lens の selective Kani lane（al-media `mp4_decode_pcm_integer_shape_wide_width32_bounded_exact`、単一 CBMC process）が稼働中であり、WSL は 31 GiB 中 available 約28 GiB・16 core であった。本 slice の lane は synvelis-gateway 内で serial のまま Verification Time 300 秒以内で完走し、他 lane との干渉による timeout・cost spike は観測されなかった。各 artifact の `.process.jsonl.gz` に process tree、sampled RSS、external timeout の有無を残した。sampled RSS は exact peak ではない。slice56 lane の最大 sampled tree RSS は 6135112 KiB、最大 sampled CBMC RSS は 4153216 KiB だった。runner observability（内蔵 peak memory、詳細 cause classifier）は lease 外残件である。

## 残件

- K-GJ-01 全域は Required / NotRun。T=1〜T=7 の short-tail 大半と T=16〜T=18 の header-only 残り、T=20〜T=24 の second-frame 領域に残余 parent がある。T=9 系列は本 slice で完結（全件 Pass 時）、T=10 系列は slice55（PR #989、merge 済み）、T=11 系列は slice54（PR #988、merge 済み）、T=12 系列は slice53（PR #987、merge 済み）、T=13 系列は slice52（PR #985、merge 済み）、T=19 系列は slice51（PR #984、merge 済み）、T=0 系列は slice50（PR #981、merge 済み）、T=14 系列は slice49（PR #980、merge 済み）、T=8 系列は slice48（PR #979、merge 済み）、T=15 系列は slice34 で完結済み。
- 16 parent は medium cost risk であり、300秒境界近傍または timeout が出た場合の再発リスクは actual verdict に従って残る。
- slice37 で採用済みの p12_t00 accepted kissat は solver-specific cost への既存依存であり、slice56 では変更していない。
- coverage baseline は slice55 merged coverage（689 rows・451 Pass / 238 Required-or-NotRun / 0 Fail）で再計上済み。target audit の freeze 記録は merge 済み origin/main 48a1328b のものとして保持する。
- cost 支配因は未確定であり、runner の solver 入口、cause classifier、exact peak memory 計測は lease 外の整備残件である。
- docs index は Coordinator が統合時に整備する。
- 全域 Sync Commit は K-GJ-01 が全域 Pass しない限り更新しない。

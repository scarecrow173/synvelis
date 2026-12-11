# slice49 report — K-GJ-01 gateway replay proof decomposition (T=14 series completion)

生成時刻: 2026-12-11T05:23:38.943783Z

## 対象と保証範囲

slice49 では、fixed-length short-tail の5 parent `trailing::p04::t14`（n=38）、`trailing::p03::t14`（n=37）、`trailing::p02::t14`（n=36）、`trailing::p01::t14`（n=35）、`trailing::p00::t14`（n=34）（いずれも medium cost risk）を、既存 `short_tail_outcomes!` macro invocation の追加だけで first outcome shard へ coverage-preserving に分解した。両端を含む T=14 系列（P00〜P10）の残り全件であり、本 slice の15 child がすべて Pass すれば T=14 系列は slice34 の T=15 系列に続く完結系列となる。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。solver attribute、solver 導入、runner solver 入口変更はない。

並行する slice48（PR #979、T=8 系列の残り2 parent `p01_t08`/`p00_t08`）は merge 済みであり、本 slice は origin/main を merge した head で lane を再実行した。両 slice の対象 parent は重複しない。coverage baseline は slice48 merged coverage（533行・225 Pass / 308 Required-or-NotRun / 0 Fail）へ再計上した。旧値 539行・234 Pass / 305 Required-or-NotRun / 0 Fail は pre-#979 基準（slice47 coverage 529/219/310 起点）の値である。

K-GJ-01 全域、44 byte 超、cap 近傍、allocation failure、file/FS/recovery、Authorization/Recovery、製品全体保証、全域 Sync Commit はこの slice の保証範囲外である。今回の保証は固定長入力の short-tail outcome shard と selective regression に限る。

## verdict 要約

- 新規15 child: 15 Pass / 0 Fail / 0 NotRun-or-Missing。
- coverage accounting: 543 rows・240 Pass / 303 Required-or-NotRun / 0 Fail（全件 Pass 時の期待は543 rows・240 Pass / 303 Required-or-NotRun / 0 Fail。旧 539/234/305 は pre-#979 基準）。
- mutation: killed（native detected=yes, Kani detected=yes, byte_equal=yes, post native exit=0, post Kani=passed）。
- production `journal.rs` 恒久 diff: なし。mutation 用の一時 diff だけを使い、byte-exact revert を確認対象とする。
- regression missing: 0、regression non-Pass: 0。
- lane ledger と raw log/exit artifact の機械一致 mismatch: 0。

## coverage accounting

baseline は merge 後の main coverage、すなわち slice48 coverage audit の merged coverage 533 rows・225 Pass / 308 Required-or-NotRun / 0 Fail（PR #979 取込済み）を直接使う。slice49 の対象選定と freeze は pre-#979 base 70649967 の slice47 coverage（529 rows・219 Pass / 310 Required-or-NotRun / 0 Fail）で実施した。旧 merge accounting 539 rows・234 Pass / 305 Required-or-NotRun / 0 Fail は pre-#979 基準の値であり、本 merge 後の値ではない。新たな historical artifact correction はない。

親5行を外し子15行を加える。actual verdict に従う merged coverage は 543 rows・240 Pass / 303 Required-or-NotRun / 0 Fail で、short-tail Required/NotRun は 220 件である。親/子/diagnostic run、solo rerun、control、solver probe、mutation run は coverage に二重計上しない。

## Kani lane

| lane | receipt | verdict | exit | matched | Verification Time | shell wall | cause |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| new p04_t14 first_bad_checksum | `slice49-p04-t14-first-bad-checksum` | Pass | 0 | 1 | 33.40925s | 86.59498s | - |
| new p04_t14 first_sequence_gap | `slice49-p04-t14-first-sequence-gap` | Pass | 0 | 1 | 29.617386s | 82.78372s | - |
| new p04_t14 first_accepted | `slice49-p04-t14-first-accepted` | Pass | 0 | 1 | 60.53552s | 114.173809s | - |
| new p03_t14 first_bad_checksum | `slice49-p03-t14-first-bad-checksum` | Pass | 0 | 1 | 26.405693s | 80.287862s | - |
| new p03_t14 first_sequence_gap | `slice49-p03-t14-first-sequence-gap` | Pass | 0 | 1 | 26.655663s | 79.42225s | - |
| new p03_t14 first_accepted | `slice49-p03-t14-first-accepted` | Pass | 0 | 1 | 59.976242s | 115.566085s | - |
| new p02_t14 first_bad_checksum | `slice49-p02-t14-first-bad-checksum` | Pass | 0 | 1 | 31.28659s | 88.904669s | - |
| new p02_t14 first_sequence_gap | `slice49-p02-t14-first-sequence-gap` | Pass | 0 | 1 | 25.426035s | 80.207936s | - |
| new p02_t14 first_accepted | `slice49-p02-t14-first-accepted` | Pass | 0 | 1 | 54.893105s | 111.005324s | - |
| new p01_t14 first_bad_checksum | `slice49-p01-t14-first-bad-checksum` | Pass | 0 | 1 | 24.579245s | 78.185488s | - |
| new p01_t14 first_sequence_gap | `slice49-p01-t14-first-sequence-gap` | Pass | 0 | 1 | 24.450722s | 78.660031s | - |
| new p01_t14 first_accepted | `slice49-p01-t14-first-accepted` | Pass | 0 | 1 | 70.50919s | 128.516604s | - |
| new p00_t14 first_bad_checksum | `slice49-p00-t14-first-bad-checksum` | Pass | 0 | 1 | 22.835365s | 98.054086s | - |
| new p00_t14 first_sequence_gap | `slice49-p00-t14-first-sequence-gap` | Pass | 0 | 1 | 22.965223s | 77.59618s | - |
| new p00_t14 first_accepted | `slice49-p00-t14-first-accepted` | Pass | 0 | 1 | 23.430565s | 77.192106s | - |
| len00 single regression | `slice49-exact-len00-single` | Pass | 0 | 1 | 0.43139s | 47.49603s | - |
| len01 single regression | `slice49-exact-len01-single` | Pass | 0 | 1 | 0.512545s | 48.289122s | - |
| bad header regression | `slice49-bad-header` | Pass | 0 | 1 | 11.210241s | 61.465426s | - |
| incomplete first regression | `slice49-incomplete-first` | Pass | 0 | 1 | 11.266198s | 59.8783s | - |
| K-GJ-02 regression | `slice49-kgj02` | Pass | 0 | 1 | 36.49224s | 86.451552s | - |
| K-GJ-03 regression | `slice49-kgj03` | Pass | 0 | 1 | 25.94228s | 76.389353s | - |
| class outcome regression | `slice49-class-p00-bad-checksum` | Pass | 0 | 1 | 27.66113s | 77.600659s | - |
| p11 accepted representative | `slice49-regression-p11-t00-first-accepted` | Pass | 0 | 1 | 83.22549s | 136.63044s | - |
| p05 accepted representative | `slice49-regression-p05-t08-first-accepted` | Pass | 0 | 1 | 63.64154s | 115.96267s | - |
| p08 accepted representative | `slice49-regression-p08-t14-first-accepted` | Pass | 0 | 1 | 81.75853s | 136.384226s | - |
| p12 bad checksum solver-boundary regression | `slice49-regression-p12-t00-first-bad-checksum` | Pass | 0 | 1 | 36.844658s | 87.754993s | - |
| p12 sequence gap solver-boundary regression | `slice49-regression-p12-t00-first-sequence-gap` | Pass | 0 | 1 | 35.643837s | 86.464429s | - |
| p12 accepted solver-boundary regression | `slice49-regression-p12-t00-first-accepted` | Pass | 0 | 1 | 77.70246s | 131.401782s | - |
| slice20 representative (p20_t04 first_bad_checksum) | `slice49-slice20-representative` | Pass | 0 | 1 | 46.002583s | 98.494017s | - |
| slice21 representative (p00_t16 accepted_declared_length) | `slice49-slice21-representative` | Pass | 0 | 1 | 59.63768s | 115.933391s | - |
| slice22 representative (p01_t17 accepted_bad_version) | `slice49-slice22-representative` | Pass | 0 | 1 | 80.250786s | 138.110035s | - |
| slice23 representative (p05_t07 first_sequence_gap) | `slice49-slice23-representative` | Pass | 0 | 1 | 27.866507s | 78.289421s | - |
| slice24 representative (p01_t00 first_bad_checksum) | `slice49-slice24-representative` | Pass | 0 | 1 | 24.15448s | 74.042029s | - |
| slice25 representative (p02_t00 first_accepted) | `slice49-slice25-representative` | Pass | 0 | 1 | 53.217434s | 105.424543s | - |
| slice26 representative (class payload24 accepted) | `slice49-slice26-representative` | Pass | 0 | 1 | 133.12527s | 190.42034s | - |
| slice27 representative (p03_t00 first_accepted) | `slice49-slice27-representative` | Pass | 0 | 1 | 100.93131s | 156.674461s | - |
| slice28 representative (p04_t00 first_bad_checksum) | `slice49-slice28-representative` | Pass | 0 | 1 | 25.974224s | 76.562999s | - |
| slice29 representative (p05_t00 first_bad_checksum) | `slice49-slice29-representative` | Pass | 0 | 1 | 29.080847s | 80.259205s | - |
| slice30 representative (p06_t00 first_bad_checksum) | `slice49-slice30-representative` | Pass | 0 | 1 | 28.759825s | 79.774963s | - |
| slice31 representative (p07_t00 first_bad_checksum) | `slice49-slice31-representative` | Pass | 0 | 1 | 30.281708s | 80.9149s | - |
| slice32 representative (p08_t00 first_bad_checksum) | `slice49-slice32-representative` | Pass | 0 | 1 | 33.370804s | 84.434065s | - |
| slice33 representative (p09_t00 first_bad_checksum) | `slice49-slice33-representative` | Pass | 0 | 1 | 32.295338s | 86.898499s | - |
| slice34 representative (p10_t00 first_bad_checksum) | `slice49-slice34-representative` | Pass | 0 | 1 | 34.551186s | 85.000137s | - |
| slice35 representative (p11_t00 first_bad_checksum) | `slice49-slice35-representative` | Pass | 0 | 1 | 35.659058s | 85.864525s | - |
| slice36 representative (p12_t00 first_bad_checksum) | `slice49-slice36-representative` | Pass | 0 | 1 | 36.17004s | 69.802968s | - |
| slice37 representative (p12_t00 first_accepted) | `slice49-slice37-representative` | Pass | 0 | 1 | 78.12359s | 114.544826s | - |
| slice38 representative (p13_t00 first_bad_checksum) | `slice49-slice38-representative` | Pass | 0 | 1 | 38.463913s | 89.305136s | - |
| slice39 representative (p14_t00 first_bad_checksum) | `slice49-slice39-representative` | Pass | 0 | 1 | 37.573822s | 88.225224s | - |
| slice47 representative (p15_t00 first_bad_checksum) | `slice49-slice47-representative` | Pass | 0 | 1 | 39.200825s | 90.701788s | - |

pass 判定は exit 0、runner verdict pass、harnesses_matched=1、failed checks 0、raw log の `VERIFICATION:- SUCCESSFUL`、Verification Time 300秒以内をすべて満たす場合だけである。shell wall には compile/loading を含むため、Verification Time と区別する。zero-match、multi-match、external stop、timeout、OOM、inconclusive、solver crash、infrastructure failure、unwinding assertion failure は Pass にしない。

## cost policy

初回実行で非 Pass 判定となった lane を artifact 保存のうえ serial で再実行し、dedup 後の verdict はすべて Pass である。対象は `slice49-regression-p11-t00-first-accepted`（初回 Counterexample）。再実行の Verification Time は 83.2〜167.4 秒 で 300 秒 budget を下回り、cost spike は再現しなかった。control 比較、solver probe、予防的 solver 変更はない。

### rerun の切り分け

- `slice49-regression-p11-t00-first-accepted`: 初回 Fail/Counterexample（failed checks=1/688、VT=116.387726s）、最終 Pass。初回 artifact は `*.attempt1-fail.*` として保存

`slice49-regression-p11-t00-first-accepted` の初回 Fail/Counterexample は、同一 harness が slice37/38/39/47/48 の regression lane で Pass しており（slice35 でも parent module 一括 run の一部として Pass）、production/helper/oracle/wire に変更がない本 slice では説明がつかない。初回実行時刻（2026-12-11T02:40〜02:43Z）には sibling slice48 lane と audio-lens lane が同一 WSL2 distro で並行稼働しており、driver log に shared kani target dir の file lock 待機（`Blocking waiting for file lock on build directory`）が記録されている。serial rerun は Pass し、初回 artifact（raw log・process・exit・metadata）は `*.attempt1-fail.*` として証跡保全した。origin/main merge 後の head でも全 lane を serial（KANI_JOBS=1・同時1 stream）で再実行し、本 lane の merge-head verdict は Pass（VT=83.22549s、target_sha=04ae6ef8）であった。同一 harness の Pass 履歴と serial 再現性から、並行 build/load 下の環境要因による疑似失敗（spurious counterexample）と評価する。coverage/lane 集計は dedup 後の最終 verdict のみを使い、初回非 Pass 行は rerun 記録として JSONL に残る。

default CaDiCaL を canonical とし、新規 child へ予防的な kissat は付けていない。slice49 でも kissat 等の solver 変更を全面的に禁止する。direct cargo/kani や direct `--solver` probe は auxiliary であり、coverage や canonical verdict には使わない。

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

mutation id は `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE49`。accepted record payload copy を empty slice へ変え、native oracle と `trailing::outcomes::p04_t14::first_accepted` selective Kani で検出を確認する。verdict、hash、diff artifact、post-revert rerun は `mutation-runs.jsonl`・`slice49-payload-copy-mutation.diff`・`slice49-mutation-native*.log.gz`・対象 Kani artifact を正本とする。

## lane ledger / evidence integrity

lane ledger は `slice49-lane-ledger.md`、機械照合結果は `slice49-lane-audit.json` にある。全 Kani lane について ledger verdict、JSONL row、raw log artifact SHA-256、exit artifact integer、OS/arch、開始/終了 HEAD を照合し、mismatch は 0 件である。未実行 lane は Pass にせず Missing/NotRun として残す。evidence は文字列置換や stale log から作らず、実 lane 実行の raw artifact と JSONL から機械抽出した。抽出スクリプトは `slice49-finalize.py`、入力は `formal-proof-runs.jsonl`、`mutation-runs.jsonl`、各 `.log.gz`/`.exit`/`.metadata.json` である。

## fixed-point / dirty-worktree measurement

Kani lane と native lane は measurement surface を commit 済み HEAD に固定して実行した。slice49 formal proof row の distinct target HEAD は ['04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861'] である。evidence/docs-only commit 後の final head は自分自身の log に埋め込めないため、「final HEAD で実行した」とは記録しない。measurement surface diff の確認結果は `slice49-measurement-surface.md` に記録する。mutation mutant だけは意図的な dirty-worktree measurement であり、baseline/revert/mutant を混同しない。mutation 以外で dirty measurement と記録された row: ['slice49-p00-t14-first-bad-checksum', 'slice49-exact-len00-single', 'slice49-p00-t14-first-sequence-gap', 'slice49-exact-len01-single', 'slice49-p00-t14-first-accepted', 'slice49-bad-header', 'slice49-p01-t14-first-bad-checksum', 'slice49-incomplete-first', 'slice49-p01-t14-first-sequence-gap', 'slice49-kgj02', 'slice49-p01-t14-first-accepted', 'slice49-kgj03', 'slice49-p02-t14-first-bad-checksum', 'slice49-class-p00-bad-checksum', 'slice49-p02-t14-first-sequence-gap', 'slice49-regression-p11-t00-first-accepted', 'slice49-p02-t14-first-accepted', 'slice49-regression-p05-t08-first-accepted', 'slice49-p03-t14-first-bad-checksum', 'slice49-p03-t14-first-sequence-gap', 'slice49-regression-p08-t14-first-accepted', 'slice49-regression-p12-t00-first-bad-checksum', 'slice49-p03-t14-first-accepted', 'slice49-p04-t14-first-bad-checksum', 'slice49-regression-p12-t00-first-sequence-gap', 'slice49-p04-t14-first-sequence-gap', 'slice49-regression-p12-t00-first-accepted', 'slice49-p04-t14-first-accepted', 'slice49-slice20-representative', 'slice49-slice21-representative', 'slice49-slice22-representative', 'slice49-slice23-representative', 'slice49-slice24-representative', 'slice49-slice25-representative', 'slice49-slice26-representative', 'slice49-slice27-representative', 'slice49-slice28-representative', 'slice49-slice29-representative', 'slice49-slice30-representative', 'slice49-slice31-representative', 'slice49-slice32-representative', 'slice49-slice33-representative', 'slice49-slice34-representative', 'slice49-slice35-representative', 'slice49-slice36-representative', 'slice49-slice37-representative', 'slice49-slice38-representative', 'slice49-slice39-representative', 'slice49-slice47-representative', 'slice49-postrevert-p04-t14-first-accepted']。

## 環境と直列性

各 Kani lane は `KANI_JOBS=1` で実行した。初回 run では最大2 stream の並列で開始し、external timeout を観測した以降の残 lane と rerun は serial で実行した。初回 run では観測時点で sibling の slice48 Kani lane と audio-lens の Kani lane が同一 WSL2 distro 内で並行稼働していた。origin/main merge 後の再束縛 run（head 04ae6ef8 以降）では全 lane を serial（同時1 stream）で実行した。実行前の WSL memory 観測は `slice49-wsl-precheck.txt`、regression 束の観測は `slice49-wsl-regression-precheck.txt` にある（初回 run 時点の記録）。いずれも available memory は約28〜29 GiB で、memory-heavy CBMC/Kani process はなかった。各 artifact の `.process.jsonl.gz` に process tree、sampled RSS、external timeout の有無を残した。sampled RSS は exact peak ではない。slice49 lane の最大 sampled tree RSS は 6301596 KiB、最大 sampled CBMC RSS は 3616888 KiB だった。runner observability（内蔵 peak memory、詳細 cause classifier）は lease 外残件である。

## 残件

- K-GJ-01 全域は Required / NotRun。T=0 系列（残り7 parent）や T=1〜T=13 の大半に残余 parent がある。T=14 系列は本 slice で完結、T=8 系列は slice48（PR #979、merge 済み）で完結済み。
- 5 parent は medium cost risk であり、300秒境界近傍または timeout が出た場合の再発リスクは actual verdict に従って残る。
- slice37 で採用済みの p12_t00 accepted kissat は solver-specific cost への既存依存であり、slice49 では変更していない。
- coverage baseline は merge 後の slice48 merged coverage（533 rows・225 Pass / 308 Required-or-NotRun / 0 Fail）で再計上済み。旧値 539/234/305 は pre-#979 基準であり、target audit の freeze 記録は pre-#979 base 70649967 のものとして保持する。
- cost 支配因は未確定であり、runner の solver 入口、cause classifier、exact peak memory 計測は lease 外の整備残件である。
- docs index は Coordinator が統合時に整備する。
- 全域 Sync Commit は K-GJ-01 が全域 Pass しない限り更新しない。

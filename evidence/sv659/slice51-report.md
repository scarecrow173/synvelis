# slice51 report — K-GJ-01 gateway replay proof decomposition (T=19 header-only series completion)

生成時刻: 2026-12-11T11:12:13.746844Z

## 対象と保証範囲

slice51 では、fixed-length header-only（`16 <= T <= 19`）の4 parent `trailing::p00::t19`（n=39）、`trailing::p01::t19`（n=40）、`trailing::p02::t19`（n=41）、`trailing::p03::t19`（n=42）（いずれも medium cost risk）を、既存 `header_without_crc_outcomes!` macro invocation の追加だけで outcome shard へ coverage-preserving に分解した。T=19 系列（P00〜P05）の残り全件であり、p04_t19 は slice21 で分解済み、p05_t19 は slice18 で直接 Pass である。本 slice の28 child がすべて Pass すれば T=19 系列は header-only 領域で最初の完結系列となる（T=15 系列は slice34、T=8 系列は slice48、T=14 系列は slice49、T=0 系列は slice50 で完結済み）。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。solver attribute、solver 導入、runner solver 入口変更はない。

slice50（PR #981、T=0 系列）は merge 済みであり、本 slice はその merge head 9d467a27 を base として lane を実行した。対象 parent は重複しない。coverage baseline は slice50 merged coverage（557行・261 Pass / 296 Required-or-NotRun / 0 Fail）をそのまま引き継ぐ。

K-GJ-01 全域、44 byte 超、cap 近傍、allocation failure、file/FS/recovery、Authorization/Recovery、製品全体保証、全域 Sync Commit はこの slice の保証範囲外である。今回の保証は固定長入力の header-only outcome shard と selective regression に限る。

## verdict 要約

- 新規28 child: 28 Pass / 0 Fail / 0 NotRun-or-Missing。
- coverage accounting: 581 rows・289 Pass / 292 Required-or-NotRun / 0 Fail（全件 Pass 時の期待は581 rows・289 Pass / 292 Required-or-NotRun / 0 Fail）。
- mutation: killed（native detected=yes, Kani detected=yes, byte_equal=yes, post native exit=0, post Kani=passed）。
- production `journal.rs` 恒久 diff: なし。mutation 用の一時 diff だけを使い、byte-exact revert を確認対象とする。
- regression missing: 0、regression non-Pass: 0。
- lane ledger と raw log/exit artifact の機械一致 mismatch: 0。

## coverage accounting

baseline は merge 後の main coverage、すなわち slice50 coverage audit の merged coverage 557 rows・261 Pass / 296 Required-or-NotRun / 0 Fail（PR #981 取込済み）を直接使う。slice51 の対象選定と freeze は同 base 9d467a27 で実施した。新たな historical artifact correction はない。

親4行を外し子28行を加える。actual verdict に従う merged coverage は 581 rows・289 Pass / 292 Required-or-NotRun / 0 Fail で、short-tail Required/NotRun は 213 件、header-only（T16〜T19 fixed-length parent）Required/NotRun は 20 件である。親/子/diagnostic run、solo rerun、control、solver probe、mutation run は coverage に二重計上しない。

## Kani lane

| lane | receipt | verdict | exit | matched | Verification Time | shell wall | cause |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| new p00_t19 first_bad_checksum | `slice51-p00-t19-first-bad-checksum` | Pass | 0 | 1 | 45.893116s | 126.628831s | - |
| new p00_t19 first_sequence_gap | `slice51-p00-t19-first-sequence-gap` | Pass | 0 | 1 | 45.976387s | 96.693629s | - |
| new p00_t19 accepted_bad_magic | `slice51-p00-t19-accepted-bad-magic` | Pass | 0 | 1 | 56.94889s | 109.366359s | - |
| new p00_t19 accepted_bad_version | `slice51-p00-t19-accepted-bad-version` | Pass | 0 | 1 | 50.963303s | 103.581738s | - |
| new p00_t19 accepted_bad_reserved | `slice51-p00-t19-accepted-bad-reserved` | Pass | 0 | 1 | 50.60186s | 102.975783s | - |
| new p00_t19 accepted_declared_length | `slice51-p00-t19-accepted-declared-length` | Pass | 0 | 1 | 47.240784s | 99.377575s | - |
| new p00_t19 accepted_truncated_payload_or_crc | `slice51-p00-t19-accepted-truncated-payload-or-crc` | Pass | 0 | 1 | 48.58323s | 101.084744s | - |
| new p01_t19 first_bad_checksum | `slice51-p01-t19-first-bad-checksum` | Pass | 0 | 1 | 85.51898s | 140.991532s | - |
| new p01_t19 first_sequence_gap | `slice51-p01-t19-first-sequence-gap` | Pass | 0 | 1 | 79.0577s | 132.993928s | - |
| new p01_t19 accepted_bad_magic | `slice51-p01-t19-accepted-bad-magic` | Pass | 0 | 1 | 128.94255s | 187.216212s | - |
| new p01_t19 accepted_bad_version | `slice51-p01-t19-accepted-bad-version` | Pass | 0 | 1 | 128.36052s | 187.409516s | - |
| new p01_t19 accepted_bad_reserved | `slice51-p01-t19-accepted-bad-reserved` | Pass | 0 | 1 | 123.50806s | 181.827931s | - |
| new p01_t19 accepted_declared_length | `slice51-p01-t19-accepted-declared-length` | Pass | 0 | 1 | 125.77587s | 183.548647s | - |
| new p01_t19 accepted_truncated_payload_or_crc | `slice51-p01-t19-accepted-truncated-payload-or-crc` | Pass | 0 | 1 | 126.18985s | 185.00623s | - |
| new p02_t19 first_bad_checksum | `slice51-p02-t19-first-bad-checksum` | Pass | 0 | 1 | 83.07232s | 138.86141s | - |
| new p02_t19 first_sequence_gap | `slice51-p02-t19-first-sequence-gap` | Pass | 0 | 1 | 83.08748s | 138.506957s | - |
| new p02_t19 accepted_bad_magic | `slice51-p02-t19-accepted-bad-magic` | Pass | 0 | 1 | 131.67072s | 190.521049s | - |
| new p02_t19 accepted_bad_version | `slice51-p02-t19-accepted-bad-version` | Pass | 0 | 1 | 139.03998s | 199.129433s | - |
| new p02_t19 accepted_bad_reserved | `slice51-p02-t19-accepted-bad-reserved` | Pass | 0 | 1 | 141.315s | 203.1165s | - |
| new p02_t19 accepted_declared_length | `slice51-p02-t19-accepted-declared-length` | Pass | 0 | 1 | 175.32614s | 247.18971s | - |
| new p02_t19 accepted_truncated_payload_or_crc | `slice51-p02-t19-accepted-truncated-payload-or-crc` | Pass | 0 | 1 | 254.417s | 365.193049s | - |
| new p03_t19 first_bad_checksum | `slice51-p03-t19-first-bad-checksum` | Pass | 0 | 1 | 82.73012s | 149.053687s | - |
| new p03_t19 first_sequence_gap | `slice51-p03-t19-first-sequence-gap` | Pass | 0 | 1 | 84.03056s | 138.49827s | - |
| new p03_t19 accepted_bad_magic | `slice51-p03-t19-accepted-bad-magic` | Pass | 0 | 1 | 163.68741s | 227.952705s | - |
| new p03_t19 accepted_bad_version | `slice51-p03-t19-accepted-bad-version` | Pass | 0 | 1 | 146.42455s | 272.126003s | - |
| new p03_t19 accepted_bad_reserved | `slice51-p03-t19-accepted-bad-reserved` | Pass | 0 | 1 | 129.1597s | 188.823691s | - |
| new p03_t19 accepted_declared_length | `slice51-p03-t19-accepted-declared-length` | Pass | 0 | 1 | 145.97873s | 209.904994s | - |
| new p03_t19 accepted_truncated_payload_or_crc | `slice51-p03-t19-accepted-truncated-payload-or-crc` | Pass | 0 | 1 | 146.11261s | 251.408598s | - |
| len00 single regression | `slice51-exact-len00-single` | Pass | 0 | 1 | 0.501651s | 48.915362s | - |
| len01 single regression | `slice51-exact-len01-single` | Pass | 0 | 1 | 0.576554s | 54.542287s | - |
| bad header regression | `slice51-bad-header` | Pass | 0 | 1 | 12.209961s | 64.823105s | - |
| incomplete first regression | `slice51-incomplete-first` | Pass | 0 | 1 | 10.576263s | 60.484601s | - |
| K-GJ-02 regression | `slice51-kgj02` | Pass | 0 | 1 | 37.229797s | 87.85561s | - |
| K-GJ-03 regression | `slice51-kgj03` | Pass | 0 | 1 | 24.731737s | 74.686824s | - |
| class outcome regression | `slice51-class-p00-bad-checksum` | Pass | 0 | 1 | 25.083477s | 74.88968s | - |
| p11 accepted representative | `slice51-regression-p11-t00-first-accepted` | Pass | 0 | 1 | 77.39119s | 131.770324s | - |
| p05 accepted representative | `slice51-regression-p05-t08-first-accepted` | Pass | 0 | 1 | 62.088966s | 115.210601s | - |
| p08 accepted representative | `slice51-regression-p08-t14-first-accepted` | Pass | 0 | 1 | 74.953865s | 129.200737s | - |
| p12 bad checksum solver-boundary regression | `slice51-regression-p12-t00-first-bad-checksum` | Pass | 0 | 1 | 37.99912s | 91.894822s | - |
| p12 sequence gap solver-boundary regression | `slice51-regression-p12-t00-first-sequence-gap` | Pass | 0 | 1 | 38.14658s | 93.306134s | - |
| p12 accepted solver-boundary regression | `slice51-regression-p12-t00-first-accepted` | Pass | 0 | 1 | 84.91367s | 143.283486s | - |
| slice20 representative (p20_t04 first_bad_checksum) | `slice51-slice20-representative` | Pass | 0 | 1 | 46.8744s | 104.962543s | - |
| slice21 representative (p00_t16 accepted_declared_length) | `slice51-slice21-representative` | Pass | 0 | 1 | 44.317802s | 96.824s | - |
| slice22 representative (p01_t17 accepted_bad_version) | `slice51-slice22-representative` | Pass | 0 | 1 | 78.60356s | 133.826188s | - |
| slice23 representative (p05_t07 first_sequence_gap) | `slice51-slice23-representative` | Pass | 0 | 1 | 29.888252s | 81.675173s | - |
| slice24 representative (p01_t00 first_bad_checksum) | `slice51-slice24-representative` | Pass | 0 | 1 | 24.157684s | 74.626977s | - |
| slice25 representative (p02_t00 first_accepted) | `slice51-slice25-representative` | Pass | 0 | 1 | 58.717617s | 113.276808s | - |
| slice26 representative (class payload24 accepted) | `slice51-slice26-representative` | Pass | 0 | 1 | 191.20949s | 305.79926s | - |
| slice27 representative (p03_t00 first_accepted) | `slice51-slice27-representative` | Pass | 0 | 1 | 81.906075s | 139.628055s | - |
| slice28 representative (p04_t00 first_bad_checksum) | `slice51-slice28-representative` | Pass | 0 | 1 | 30.803114s | 83.603018s | - |
| slice29 representative (p05_t00 first_bad_checksum) | `slice51-slice29-representative` | Pass | 0 | 1 | 33.00742s | 88.337374s | - |
| slice30 representative (p06_t00 first_bad_checksum) | `slice51-slice30-representative` | Pass | 0 | 1 | 33.95477s | 93.553324s | - |
| slice31 representative (p07_t00 first_bad_checksum) | `slice51-slice31-representative` | Pass | 0 | 1 | 35.041313s | 91.67661s | - |
| slice32 representative (p08_t00 first_bad_checksum) | `slice51-slice32-representative` | Pass | 0 | 1 | 34.862453s | 90.908505s | - |
| slice33 representative (p09_t00 first_bad_checksum) | `slice51-slice33-representative` | Pass | 0 | 1 | 37.85179s | 92.817694s | - |
| slice34 representative (p10_t00 first_bad_checksum) | `slice51-slice34-representative` | Pass | 0 | 1 | 38.451275s | 93.142767s | - |
| slice35 representative (p11_t00 first_bad_checksum) | `slice51-slice35-representative` | Pass | 0 | 1 | 43.345737s | 118.318438s | - |
| slice36 representative (p12_t00 first_bad_checksum) | `slice51-slice36-representative` | Pass | 0 | 1 | 38.843697s | 75.111779s | - |
| slice37 representative (p12_t00 first_accepted) | `slice51-slice37-representative` | Pass | 0 | 1 | 82.63301s | 122.290547s | - |
| slice38 representative (p13_t00 first_bad_checksum) | `slice51-slice38-representative` | Pass | 0 | 1 | 40.89319s | 96.779519s | - |
| slice39 representative (p14_t00 first_bad_checksum) | `slice51-slice39-representative` | Pass | 0 | 1 | 41.51513s | 95.685157s | - |
| slice47 representative (p15_t00 first_bad_checksum) | `slice51-slice47-representative` | Pass | 0 | 1 | 41.13234s | 102.505559s | - |
| slice48 representative (p01_t08 first_bad_checksum) | `slice51-slice48-representative` | Pass | 0 | 1 | 26.293873s | 80.114997s | - |
| slice49 representative (p04_t14 first_bad_checksum) | `slice51-slice49-representative` | Pass | 0 | 1 | 26.115515s | 80.400178s | - |
| slice50 representative (p22_t00 first_accepted) | `slice51-slice50-representative` | Pass | 0 | 1 | 116.62398s | 175.409109s | - |

pass 判定は exit 0、runner verdict pass、harnesses_matched=1、failed checks 0、raw log の `VERIFICATION:- SUCCESSFUL`、Verification Time 300秒以内をすべて満たす場合だけである。shell wall には compile/loading を含むため、Verification Time と区別する。zero-match、multi-match、external stop、timeout、OOM、inconclusive、solver crash、infrastructure failure、unwinding assertion failure は Pass にしない。

## cost policy

cost spike と external timeout は新規28 childでは観測されなかった。solo rerun、control 比較、solver probe は実施せず、予防的 solver 変更もない。

default CaDiCaL を canonical とし、新規 child へ予防的な kissat は付けていない。slice51 でも kissat 等の solver 変更を全面的に禁止する。direct cargo/kani や direct `--solver` probe は auxiliary であり、coverage や canonical verdict には使わない。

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

mutation id は `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE51`。accepted record payload copy を empty slice へ変え、native oracle と `trailing::outcomes::p03_t19::accepted_declared_length` selective Kani で検出を確認する。verdict、hash、diff artifact、post-revert rerun は `mutation-runs.jsonl`・`slice51-payload-copy-mutation.diff`・`slice51-mutation-native*.log.gz`・対象 Kani artifact を正本とする。

## lane ledger / evidence integrity

lane ledger は `slice51-lane-ledger.md`、機械照合結果は `slice51-lane-audit.json` にある。全 Kani lane について ledger verdict、JSONL row、raw log artifact SHA-256、exit artifact integer、OS/arch、開始/終了 HEAD を照合し、mismatch は 0 件である。未実行 lane は Pass にせず Missing/NotRun として残す。evidence は文字列置換や stale log から作らず、実 lane 実行の raw artifact と JSONL から機械抽出した。抽出スクリプトは `slice51-finalize.py`、入力は `formal-proof-runs.jsonl`、`mutation-runs.jsonl`、各 `.log.gz`/`.exit`/`.metadata.json` である。

## fixed-point / dirty-worktree measurement

Kani lane と native lane は measurement surface を commit 済み HEAD に固定して実行した。slice51 formal proof row の distinct target HEAD は ['72421a9b15dd7048d9872b4a63b4fff21d818718'] である。evidence/docs-only commit 後の final head は自分自身の log に埋め込めないため、「final HEAD で実行した」とは記録しない。measurement surface diff の確認結果は `slice51-measurement-surface.md` に記録する。mutation mutant だけは意図的な dirty-worktree measurement であり、baseline/revert/mutant を混同しない。mutation 以外で dirty measurement と記録された row: ['slice51-postrevert-p03-t19-accepted-declared-length']。

## 環境と直列性

各 Kani lane は `KANI_JOBS=1` で実行した。全 lane を serial（KANI_JOBS=1・同時1 stream）で実行した。実行前の WSL memory 観測は `slice51-wsl-precheck.txt` にある。いずれも available memory は約28〜29 GiB で、memory-heavy CBMC/Kani process はなかった。各 artifact の `.process.jsonl.gz` に process tree、sampled RSS、external timeout の有無を残した。sampled RSS は exact peak ではない。slice51 lane の最大 sampled tree RSS は 6107744 KiB、最大 sampled CBMC RSS は 4192088 KiB だった。runner observability（内蔵 peak memory、詳細 cause classifier）は lease 外残件である。

## 残件

- K-GJ-01 全域は Required / NotRun。T=1〜T=13 の大半と T=16〜T=18 の header-only 残り、T=20〜T=24 の second-frame 領域に残余 parent がある。T=19 系列は本 slice で完結（全件 Pass 時）、T=0 系列は slice50（PR #981、merge 済み）、T=14 系列は slice49（PR #980、merge 済み）、T=8 系列は slice48（PR #979、merge 済み）、T=15 系列は slice34 で完結済み。
- 4 parent は medium cost risk であり、300秒境界近傍または timeout が出た場合の再発リスクは actual verdict に従って残る。
- slice37 で採用済みの p12_t00 accepted kissat は solver-specific cost への既存依存であり、slice51 では変更していない。
- coverage baseline は merge 後の slice50 merged coverage（557 rows・261 Pass / 296 Required-or-NotRun / 0 Fail）で再計上済み。target audit の freeze 記録は同 base 9d467a27 のものとして保持する。
- cost 支配因は未確定であり、runner の solver 入口、cause classifier、exact peak memory 計測は lease 外の整備残件である。
- docs index は Coordinator が統合時に整備する。
- 全域 Sync Commit は K-GJ-01 が全域 Pass しない限り更新しない。

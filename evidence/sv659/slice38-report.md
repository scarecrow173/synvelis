# slice38 report — K-GJ-01 gateway replay proof decomposition

生成時刻: 2026-12-07T05:17:18.538834Z

## 対象と保証範囲

slice38 では、fixed-length short-tail の3 parent `trailing::p13::t00`（n=33）、`trailing::p04::t08`（n=32）、`trailing::p07::t14`（n=41）を、既存 `short_tail_outcomes!` macro invocation の追加だけで first outcome shard へ coverage-preserving に分解した。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。solver attribute は追加していない。

K-GJ-01 全域、44 byte 超、cap 近傍、allocation failure、file/FS/recovery、Authorization/Recovery、製品全体保証、全域 Sync Commit はこの slice の保証範囲外である。今回の保証は固定長入力の short-tail outcome shard と selective regression に限る。

## verdict 要約

- 新規9 child: 9 Pass / 0 Fail / 0 NotRun-or-Missing。
- coverage accounting: 517 rows・201 Pass / 316 Required-or-NotRun / 0 Fail（全件 Pass 時の期待は517 rows・201 Pass / 316 Required-or-NotRun / 0 Fail）。
- mutation: killed（native detected=yes, Kani detected=yes, byte_equal=yes, post native exit=0, post Kani=passed）。
- production `journal.rs` 恒久 diff: なし。mutation 用の一時 diff だけを使い、byte-exact revert を確認対象とする。
- regression missing: 0、regression non-Pass: 0。

## coverage accounting

corrected baseline は 511 rows・192 Pass / 319 Required-or-NotRun / 0 Fail である。`slice37-coverage-audit.json` の `remaining_short_tail_required_notrun=235`・`T00=9` は合計319、non-short-tail 83、T=0 未分解 parent 10件と整合しない historical artifact なので引き継がない。slice38 baseline は short_tail 236・T00=10 とする。

親3行を外し子9行を加える。actual verdict に従う merged coverage は 517 rows・201 Pass / 316 Required-or-NotRun / 0 Fail で、short-tail Required/NotRun は 233 件である。親/子/diagnostic run、solo rerun、control、solver probe、mutation run は coverage に二重計上しない。

## Kani lane

| lane | receipt | verdict | exit | matched | Verification Time | shell wall | cause |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| new p13_t00 first_bad_checksum | `slice38-p13-t00-first-bad-checksum` | Pass | 0 | 1 | 45.88919s | 125.560453s | - |
| new p13_t00 first_sequence_gap | `slice38-p13-t00-first-sequence-gap` | Pass | 0 | 1 | 83.08562s | 296.140361s | - |
| new p13_t00 first_accepted | `slice38-p13-t00-first-accepted` | Pass | 0 | 1 | 287.84433s | 370.739036s | - |
| new p04_t08 first_bad_checksum | `slice38-p04-t08-first-bad-checksum` | Pass | 0 | 1 | 30.44607s | 209.400919s | - |
| new p04_t08 first_sequence_gap | `slice38-p04-t08-first-sequence-gap` | Pass | 0 | 1 | 29.48958s | 81.649143s | - |
| new p04_t08 first_accepted | `slice38-p04-t08-first-accepted` | Pass | 0 | 1 | 65.76399s | 122.154108s | - |
| new p07_t14 first_bad_checksum | `slice38-p07-t14-first-bad-checksum` | Pass | 0 | 1 | 32.361717s | 83.899224s | - |
| new p07_t14 first_sequence_gap | `slice38-p07-t14-first-sequence-gap` | Pass | 0 | 1 | 31.943354s | 84.689185s | - |
| new p07_t14 first_accepted | `slice38-p07-t14-first-accepted` | Pass | 0 | 1 | 68.73009s | 120.097234s | - |
| len00 single regression | `slice38-exact-len00-single` | Pass | 0 | 1 | 0.475836s | 47.501s | - |
| len01 single regression | `slice38-exact-len01-single` | Pass | 0 | 1 | 0.410408s | 46.9966s | - |
| bad header regression | `slice38-bad-header` | Pass | 0 | 1 | 10.276357s | 58.471845s | - |
| incomplete first regression | `slice38-incomplete-first` | Pass | 0 | 1 | 10.836737s | 57.758509s | - |
| K-GJ-02 regression | `slice38-kgj02` | Pass | 0 | 1 | 35.148506s | 84.227991s | - |
| K-GJ-03 regression | `slice38-kgj03` | Pass | 0 | 1 | 24.129236s | 72.401229s | - |
| class outcome regression | `slice38-class-p00-bad-checksum` | Pass | 0 | 1 | 24.842772s | 72.918992s | - |
| p11 accepted representative | `slice38-regression-p11-t00-first-accepted` | Pass | 0 | 1 | 77.03586s | 127.945647s | - |
| p05 accepted representative | `slice38-regression-p05-t08-first-accepted` | Pass | 0 | 1 | 59.378544s | 109.318531s | - |
| p08 accepted representative | `slice38-regression-p08-t14-first-accepted` | Pass | 0 | 1 | 76.10081s | 127.805315s | - |
| p12 bad checksum solver-boundary regression | `slice38-regression-p12-t00-first-bad-checksum` | Pass | 0 | 1 | 39.456005s | 92.561354s | - |
| p12 sequence gap solver-boundary regression | `slice38-regression-p12-t00-first-sequence-gap` | Pass | 0 | 1 | 34.20633s | 86.66505s | - |
| p12 accepted solver-boundary regression | `slice38-regression-p12-t00-first-accepted` | Pass | 0 | 1 | 77.25571s | 129.475698s | - |
| slice20 representative (p20_t04 first_bad_checksum) | `slice38-slice20-representative` | Pass | 0 | 1 | 43.52527s | 95.817303s | - |
| slice21 representative (p00_t16 accepted_declared_length) | `slice38-slice21-representative` | Pass | 0 | 1 | 44.476627s | 95.769501s | - |
| slice22 representative (p01_t17 accepted_bad_version) | `slice38-slice22-representative` | Pass | 0 | 1 | 96.78089s | 151.753291s | - |
| slice23 representative (p05_t07 first_sequence_gap) | `slice38-slice23-representative` | Pass | 0 | 1 | 51.459106s | 126.213374s | - |
| slice24 representative (p01_t00 first_bad_checksum) | `slice38-slice24-representative` | Pass | 0 | 1 | 121.0935s | 280.611291s | - |
| slice25 representative (p02_t00 first_accepted) | `slice38-slice25-representative` | Pass | 0 | 1 | 140.82039s | 199.717147s | - |
| slice26 representative (class payload24 accepted) | `slice38-slice26-representative` | Pass | 0 | 1 | 140.42867s | 326.740039s | - |
| slice27 representative (p03_t00 first_accepted) | `slice38-slice27-representative` | Pass | 0 | 1 | 72.61777s | 125.26642s | - |
| slice28 representative (p04_t00 first_bad_checksum) | `slice38-slice28-representative` | Pass | 0 | 1 | 25.04241s | 74.256375s | - |
| slice29 representative (p05_t00 first_bad_checksum) | `slice38-slice29-representative` | Pass | 0 | 1 | 54.454113s | 105.010194s | - |
| slice30 representative (p06_t00 first_bad_checksum) | `slice38-slice30-representative` | Pass | 0 | 1 | 35.402733s | 140.401221s | - |
| slice31 representative (p07_t00 first_bad_checksum) | `slice38-slice31-representative` | Pass | 0 | 1 | 31.312826s | 82.890777s | - |
| slice32 representative (p08_t00 first_bad_checksum) | `slice38-slice32-representative` | Pass | 0 | 1 | 31.187353s | 83.135581s | - |
| slice33 representative (p09_t00 first_bad_checksum) | `slice38-slice33-representative` | Pass | 0 | 1 | 32.526726s | 84.192723s | - |
| slice34 representative (p10_t00 first_bad_checksum) | `slice38-slice34-representative` | Pass | 0 | 1 | 46.517696s | 97.768899s | - |
| slice35 representative (p11_t00 first_bad_checksum) | `slice38-slice35-representative` | Pass | 0 | 1 | 32.48134s | 81.455881s | - |
| slice36 representative (p12_t00 first_bad_checksum) | `slice38-slice36-representative` | Pass | 0 | 1 | 36.820435s | 70.771754s | - |
| slice37 representative (p12_t00 first_accepted) | `slice38-slice37-representative` | Pass | 0 | 1 | 278.37204s | 330.004417s | - |

pass 判定は exit 0、runner verdict pass、harnesses_matched=1、failed checks 0、raw log の `VERIFICATION:- SUCCESSFUL`、Verification Time 300秒以内をすべて満たす場合だけである。shell wall には compile/loading を含むため、Verification Time と区別する。zero-match、multi-match、external stop、timeout、OOM、inconclusive、solver crash、infrastructure failure、unwinding assertion failure は Pass にしない。

## measurement surface / dirty-worktree provenance

Kani lane と mutation lane は first commit 前の dirty worktree で実行した。ledger の `target_sha` と mutation ledger の `head` は base commit `7db17c45be0edf8015aaf8fb0a45b99dbc296deb` であり、proof 対象の `outcomes.rs` 追加は当時 uncommitted diff だった。測定時の harness 内容は43件すべての ledger row で `outcomes_harness_sha256=EB6AE7CAA14B9BF70FADB4D85C8113B1D87C264343C8CAC8FA5BBAD4A4E104C8` に固定され、最終 worktree の `outcomes.rs` SHA256 と一致する。post-merge native lane は merge commit `05d435b2d1b5d5eee2a6ccb47269c25151030f1d` で実行し、後続 evidence/docs-only commit に measurement surface diff はない。詳細は [slice38-measurement-surface.md](slice38-measurement-surface.md) を正本とする。

## cost policy

cost spike 候補または external timeout がある: `slice38-p13-t00-first-accepted`。切り分け結果は report と必要な cost-isolation メモを参照する。

default CaDiCaL を canonical とし、新規 child へ予防的な kissat は付けていない。direct cargo/kani や direct `--solver` probe は auxiliary であり、coverage や canonical verdict には使わない。

## native lane

| command | exit |
| --- | ---: |
| `mise run fmt-check` | 1 |
| `mise exec -- cargo fmt -p synvelis-gateway -- --check` | 0 |
| `mise run check synvelis-gateway` | 0 |
| `mise run lint synvelis-gateway` | 0 |
| `mise run test synvelis-gateway` | 0 |
| `mise run test-formal` | 0 |
| `mise exec -- prek run --all-files` | 0 |

`mise run fmt-check` の Windows os error 206 は InfrastructureFailure であり proof failure や product failure ではない。package-scoped `mise exec -- cargo fmt -p synvelis-gateway -- --check` は補助証拠（canonical = mise）である。初回 `mise run test-formal` は compile 途中で rust diagnostic のない exit 1 を記録したが、直後の rerun と最終 rerun は exit 0 だった。初回分は `slice38-native-initial.log.gz` に保存し、cache/build infrastructure の transient failure として報告する。proof failure や product failure としては扱わない。

## mutation / proof integrity

mutation id は `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE38`。accepted record payload copy を empty slice へ変え、native oracle と `trailing::outcomes::p04_t08::first_accepted` selective Kani で検出を確認する。verdict、hash、diff artifact、post-revert rerun は `mutation-runs.jsonl`・`slice38-payload-copy-mutation.diff`・`slice38-mutation-native.log.gz`・対象 Kani artifact を正本とする。

## 環境と直列性

すべての Kani lane は `KANI_JOBS=1`・直列である。実行前の WSL memory 観測は `slice38-wsl-precheck.txt` にあり、available memory は約30 GiB、31 GiB 級または CBMC/Kani の memory-heavy process はなかった。audio-lens#274、他の Kani slice、手動 CBMC と同時実行していない。各 artifact の `.process.jsonl.gz` に process tree、sampled RSS、external timeout の有無を残した。sampled RSS は exact peak ではない。slice38 lane の最大 sampled tree RSS は 6122244 KiB、最大 sampled CBMC RSS は 3690456 KiB だった。runner observability（内蔵 peak memory、詳細 cause classifier）は lease 外残件である。

## 残件

- K-GJ-01 全域は Required / NotRun。T=0、T=8、T=14 系列にも残余 parent がある。
- slice37 で採用した p12_t00 accepted の kissat は solver-specific cost への依存であり、run 間変動の再発リスクが残る。
- cost 支配因は slice37 時点でも未確定であり、runner の solver 入口、cause classifier、exact peak memory 計測は lease 外の整備残件である。
- docs index は Coordinator が統合時に整備する。
- 全域 Sync Commit は K-GJ-01 が全域 Pass しない限り更新しない。

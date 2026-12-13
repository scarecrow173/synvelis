# slice58 report — K-GJ-01 gateway replay proof decomposition (T=6 series completion)

生成時刻: 2026-12-13T05:17:58.590840Z

## 対象と保証範囲

slice58 では、fixed-length short-tail（`T < 16`）の残り19 parent `trailing::p18::t06`（n=44）から `trailing::p00::t06`（n=26）まで全19件（いずれも medium cost risk）を、既存 `short_tail_outcomes!` macro invocation の追加だけで first outcome shard へ coverage-preserving に分解した。T=6 系列（P00〜P18）の残り全件であり、分解・直接 Pass 済みの parent はない。本 slice の57 child がすべて Pass すれば T=6 系列は slice34 の T=15 系列、slice48 の T=8 系列、slice49 の T=14 系列、slice50 の T=0 系列、slice51 の T=19 header-only 系列、slice52 の T=13 系列、slice53 の T=12 系列、slice54 の T=11 系列、slice55 の T=10 系列、slice56 の T=9 系列、slice57 の T=7 系列に続く完結系列となる。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。solver attribute、solver 導入、runner solver 入口変更はない。

slice57（PR #991、T=7 系列）は merge 済みであり、本 slice は merge 後の origin/main 6d57971f（PR #999 の ruviform pin bump で Cargo.lock が変化）を直接 base として lane を実行した。対象 parent は重複しない。coverage baseline は slice57 coverage audit の merged coverage（755行・550 Pass / 205 Required-or-NotRun / 0 Fail、PR #991 時点）をそのまま引き継ぐ。

K-GJ-01 全域、44 byte 超、cap 近傍、allocation failure、file/FS/recovery、Authorization/Recovery、製品全体保証、全域 Sync Commit はこの slice の保証範囲外である。今回の保証は固定長入力の short-tail outcome shard と selective regression に限る。

## verdict 要約

- 新規57 child: 57 Pass / 0 Fail / 0 NotRun-or-Missing。
- coverage accounting: 793 rows・607 Pass / 186 Required-or-NotRun / 0 Fail（全件 Pass 時の期待は793 rows・607 Pass / 186 Required-or-NotRun / 0 Fail）。
- mutation: killed（native detected=yes, Kani detected=yes, byte_equal=yes, post native exit=0, post Kani=passed）。
- production `journal.rs` 恒久 diff: なし。mutation 用の一時 diff だけを使い、byte-exact revert を確認対象とする。
- regression missing: 0、regression non-Pass: 0。
- lane ledger と raw log/exit artifact の機械一致 mismatch: 0。

## coverage accounting

baseline は slice57 coverage audit の merged coverage 755 rows・550 Pass / 205 Required-or-NotRun / 0 Fail（PR #991 時点）を直接使う。slice58 の対象選定と freeze は merge 済み origin/main 6d57971f で実施した。新たな historical artifact correction はない。

親19行を外し子57行を加える。actual verdict に従う merged coverage は 793 rows・607 Pass / 186 Required-or-NotRun / 0 Fail で、short-tail Required/NotRun は 107 件、header-only（T16〜T19 fixed-length parent）Required/NotRun は 20 件である。親/子/diagnostic run、solo rerun、control、solver probe、mutation run は coverage に二重計上しない。

## Kani lane

| lane | receipt | verdict | exit | matched | Verification Time | shell wall | cause |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| new p18_t06 first_bad_checksum | `slice58-p18-t06-first-bad-checksum` | Pass | 0 | 1 | 37.65274s | 106.237157s | - |
| new p18_t06 first_sequence_gap | `slice58-p18-t06-first-sequence-gap` | Pass | 0 | 1 | 39.70184s | 95.014631s | - |
| new p18_t06 first_accepted | `slice58-p18-t06-first-accepted` | Pass | 0 | 1 | 92.244125s | 147.411054s | - |
| new p17_t06 first_bad_checksum | `slice58-p17-t06-first-bad-checksum` | Pass | 0 | 1 | 36.50466s | 86.274269s | - |
| new p17_t06 first_sequence_gap | `slice58-p17-t06-first-sequence-gap` | Pass | 0 | 1 | 37.49425s | 87.187272s | - |
| new p17_t06 first_accepted | `slice58-p17-t06-first-accepted` | Pass | 0 | 1 | 90.809654s | 145.228699s | - |
| new p16_t06 first_bad_checksum | `slice58-p16-t06-first-bad-checksum` | Pass | 0 | 1 | 35.354115s | 84.52552s | - |
| new p16_t06 first_sequence_gap | `slice58-p16-t06-first-sequence-gap` | Pass | 0 | 1 | 35.63244s | 85.052708s | - |
| new p16_t06 first_accepted | `slice58-p16-t06-first-accepted` | Pass | 0 | 1 | 85.93267s | 139.691603s | - |
| new p15_t06 first_bad_checksum | `slice58-p15-t06-first-bad-checksum` | Pass | 0 | 1 | 33.70036s | 83.113657s | - |
| new p15_t06 first_sequence_gap | `slice58-p15-t06-first-sequence-gap` | Pass | 0 | 1 | 34.163986s | 83.377899s | - |
| new p15_t06 first_accepted | `slice58-p15-t06-first-accepted` | Pass | 0 | 1 | 95.94376s | 151.865922s | - |
| new p14_t06 first_bad_checksum | `slice58-p14-t06-first-bad-checksum` | Pass | 0 | 1 | 48.861378s | 212.942288s | - |
| new p14_t06 first_sequence_gap | `slice58-p14-t06-first-sequence-gap` | Pass | 0 | 1 | 167.79597s | 260.540885s | - |
| new p14_t06 first_accepted | `slice58-p14-t06-first-accepted` | Pass | 0 | 1 | 165.05121s | 282.479338s | - |
| new p13_t06 first_bad_checksum | `slice58-p13-t06-first-bad-checksum` | Pass | 0 | 1 | 52.784855s | 132.948437s | - |
| new p13_t06 first_sequence_gap | `slice58-p13-t06-first-sequence-gap` | Pass | 0 | 1 | 110.82948s | 200.600191s | - |
| new p13_t06 first_accepted | `slice58-p13-t06-first-accepted` | Pass | 0 | 1 | 149.3189s | 225.5883s | - |
| new p12_t06 first_bad_checksum | `slice58-p12-t06-first-bad-checksum` | Pass | 0 | 1 | 38.441113s | 103.888835s | - |
| new p12_t06 first_sequence_gap | `slice58-p12-t06-first-sequence-gap` | Pass | 0 | 1 | 36.31669s | 96.461474s | - |
| new p12_t06 first_accepted | `slice58-p12-t06-first-accepted` | Pass | 0 | 1 | 97.523056s | 165.312478s | - |
| new p11_t06 first_bad_checksum | `slice58-p11-t06-first-bad-checksum` | Pass | 0 | 1 | 43.26961s | 137.983496s | - |
| new p11_t06 first_sequence_gap | `slice58-p11-t06-first-sequence-gap` | Pass | 0 | 1 | 39.05047s | 105.586408s | - |
| new p11_t06 first_accepted | `slice58-p11-t06-first-accepted` | Pass | 0 | 1 | 96.00852s | 183.811977s | - |
| new p10_t06 first_bad_checksum | `slice58-p10-t06-first-bad-checksum` | Pass | 0 | 1 | 40.639153s | 244.787503s | - |
| new p10_t06 first_sequence_gap | `slice58-p10-t06-first-sequence-gap` | Pass | 0 | 1 | 74.22755s | 150.356737s | - |
| new p10_t06 first_accepted | `slice58-p10-t06-first-accepted` | Pass | 0 | 1 | 203.3603s | 329.427643s | - |
| new p09_t06 first_bad_checksum | `slice58-p09-t06-first-bad-checksum` | Pass | 0 | 1 | 111.080536s | 396.438045s | - |
| new p09_t06 first_sequence_gap | `slice58-p09-t06-first-sequence-gap` | Pass | 0 | 1 | 73.009s | 184.798642s | - |
| new p09_t06 first_accepted | `slice58-p09-t06-first-accepted` | Pass | 0 | 1 | 219.0174s | 493.16448s | - |
| new p08_t06 first_bad_checksum | `slice58-p08-t06-first-bad-checksum` | Pass | 0 | 1 | 44.73983s | 165.379906s | - |
| new p08_t06 first_sequence_gap | `slice58-p08-t06-first-sequence-gap` | Pass | 0 | 1 | 42.424603s | 106.058542s | - |
| new p08_t06 first_accepted | `slice58-p08-t06-first-accepted` | Pass | 0 | 1 | 79.91164s | 147.468385s | - |
| new p07_t06 first_bad_checksum | `slice58-p07-t06-first-bad-checksum` | Pass | 0 | 1 | 28.181637s | 77.522435s | - |
| new p07_t06 first_sequence_gap | `slice58-p07-t06-first-sequence-gap` | Pass | 0 | 1 | 28.498201s | 77.920873s | - |
| new p07_t06 first_accepted | `slice58-p07-t06-first-accepted` | Pass | 0 | 1 | 64.13439s | 118.468287s | - |
| new p06_t06 first_bad_checksum | `slice58-p06-t06-first-bad-checksum` | Pass | 0 | 1 | 29.041733s | 80.46662s | - |
| new p06_t06 first_sequence_gap | `slice58-p06-t06-first-sequence-gap` | Pass | 0 | 1 | 28.978481s | 78.862636s | - |
| new p06_t06 first_accepted | `slice58-p06-t06-first-accepted` | Pass | 0 | 1 | 66.255684s | 120.768159s | - |
| new p05_t06 first_bad_checksum | `slice58-p05-t06-first-bad-checksum` | Pass | 0 | 1 | 27.19735s | 76.669309s | - |
| new p05_t06 first_sequence_gap | `slice58-p05-t06-first-sequence-gap` | Pass | 0 | 1 | 27.622728s | 77.394935s | - |
| new p05_t06 first_accepted | `slice58-p05-t06-first-accepted` | Pass | 0 | 1 | 77.231804s | 137.351529s | - |
| new p04_t06 first_bad_checksum | `slice58-p04-t06-first-bad-checksum` | Pass | 0 | 1 | 26.599417s | 77.116279s | - |
| new p04_t06 first_sequence_gap | `slice58-p04-t06-first-sequence-gap` | Pass | 0 | 1 | 54.49669s | 111.299627s | - |
| new p04_t06 first_accepted | `slice58-p04-t06-first-accepted` | Pass | 0 | 1 | 283.3999s | 400.178911s | - |
| new p03_t06 first_bad_checksum | `slice58-p03-t06-first-bad-checksum` | Pass | 0 | 1 | 83.89871s | 261.683952s | - |
| new p03_t06 first_sequence_gap | `slice58-p03-t06-first-sequence-gap` | Pass | 0 | 1 | 35.57072s | 106.175688s | - |
| new p03_t06 first_accepted | `slice58-p03-t06-first-accepted` | Pass | 0 | 1 | 60.748505s | 215.771494s | - |
| new p02_t06 first_bad_checksum | `slice58-p02-t06-first-bad-checksum` | Pass | 0 | 1 | 29.654333s | 92.366157s | - |
| new p02_t06 first_sequence_gap | `slice58-p02-t06-first-sequence-gap` | Pass | 0 | 1 | 29.278025s | 89.784198s | - |
| new p02_t06 first_accepted | `slice58-p02-t06-first-accepted` | Pass | 0 | 1 | 58.169468s | 119.124034s | - |
| new p01_t06 first_bad_checksum | `slice58-p01-t06-first-bad-checksum` | Pass | 0 | 1 | 46.605576s | 109.02155s | - |
| new p01_t06 first_sequence_gap | `slice58-p01-t06-first-sequence-gap` | Pass | 0 | 1 | 33.884907s | 91.272566s | - |
| new p01_t06 first_accepted | `slice58-p01-t06-first-accepted` | Pass | 0 | 1 | 73.70769s | 138.193533s | - |
| new p00_t06 first_bad_checksum | `slice58-p00-t06-first-bad-checksum` | Pass | 0 | 1 | 23.515663s | 81.328936s | - |
| new p00_t06 first_sequence_gap | `slice58-p00-t06-first-sequence-gap` | Pass | 0 | 1 | 29.910454s | 87.535841s | - |
| new p00_t06 first_accepted | `slice58-p00-t06-first-accepted` | Pass | 0 | 1 | 28.07945s | 129.916551s | - |
| len00 single regression | `slice58-exact-len00-single` | Pass | 0 | 1 | 1.143743s | 76.66316s | - |
| len01 single regression | `slice58-exact-len01-single` | Pass | 0 | 1 | 0.585698s | 58.571861s | - |
| bad header regression | `slice58-bad-header` | Pass | 0 | 1 | 12.53338s | 97.620637s | - |
| incomplete first regression | `slice58-incomplete-first` | Pass | 0 | 1 | 15.677741s | 106.906121s | - |
| K-GJ-02 regression | `slice58-kgj02` | Pass | 0 | 1 | 40.86795s | 220.62682s | - |
| K-GJ-03 regression | `slice58-kgj03` | Pass | 0 | 1 | 26.71135s | 82.597756s | - |
| class outcome regression | `slice58-class-p00-bad-checksum` | Pass | 0 | 1 | 23.347433s | 75.965217s | - |
| p11 accepted representative | `slice58-regression-p11-t00-first-accepted` | Pass | 0 | 1 | 138.60545s | 208.927858s | - |
| p05 accepted representative | `slice58-regression-p05-t08-first-accepted` | Pass | 0 | 1 | 113.801926s | 184.796045s | - |
| p08 accepted representative | `slice58-regression-p08-t14-first-accepted` | Pass | 0 | 1 | 158.53813s | 228.85948s | - |
| p12 bad checksum solver-boundary regression | `slice58-regression-p12-t00-first-bad-checksum` | Pass | 0 | 1 | 44.013206s | 105.603184s | - |
| p12 sequence gap solver-boundary regression | `slice58-regression-p12-t00-first-sequence-gap` | Pass | 0 | 1 | 40.229687s | 100.257313s | - |
| p12 accepted solver-boundary regression | `slice58-regression-p12-t00-first-accepted` | Pass | 0 | 1 | 86.19568s | 150.895109s | - |
| slice20 representative (p20_t04 first_bad_checksum) | `slice58-slice20-representative` | Pass | 0 | 1 | 47.257565s | 132.096906s | - |
| slice21 representative (p00_t16 accepted_declared_length) | `slice58-slice21-representative` | Pass | 0 | 1 | 53.404133s | 107.65583s | - |
| slice22 representative (p01_t17 accepted_bad_version) | `slice58-slice22-representative` | Pass | 0 | 1 | 75.513245s | 129.295659s | - |
| slice23 representative (p05_t07 first_sequence_gap) | `slice58-slice23-representative` | Pass | 0 | 1 | 27.084515s | 76.220436s | - |
| slice24 representative (p01_t00 first_bad_checksum) | `slice58-slice24-representative` | Pass | 0 | 1 | 27.810146s | 78.518174s | - |
| slice25 representative (p02_t00 first_accepted) | `slice58-slice25-representative` | Pass | 0 | 1 | 60.842175s | 146.717668s | - |
| slice26 representative (class payload24 accepted) | `slice58-slice26-representative` | Pass | 0 | 1 | 151.31831s | 225.943292s | - |
| slice27 representative (p03_t00 first_accepted) | `slice58-slice27-representative` | Pass | 0 | 1 | 72.99002s | 130.041978s | - |
| slice28 representative (p04_t00 first_bad_checksum) | `slice58-slice28-representative` | Pass | 0 | 1 | 26.487635s | 78.169414s | - |
| slice29 representative (p05_t00 first_bad_checksum) | `slice58-slice29-representative` | Pass | 0 | 1 | 33.468647s | 84.508394s | - |
| slice30 representative (p06_t00 first_bad_checksum) | `slice58-slice30-representative` | Pass | 0 | 1 | 28.115892s | 80.594415s | - |
| slice31 representative (p07_t00 first_bad_checksum) | `slice58-slice31-representative` | Pass | 0 | 1 | 30.285542s | 81.837494s | - |
| slice32 representative (p08_t00 first_bad_checksum) | `slice58-slice32-representative` | Pass | 0 | 1 | 29.192198s | 79.299472s | - |
| slice33 representative (p09_t00 first_bad_checksum) | `slice58-slice33-representative` | Pass | 0 | 1 | 31.951548s | 84.528492s | - |
| slice34 representative (p10_t00 first_bad_checksum) | `slice58-slice34-representative` | Pass | 0 | 1 | 62.71548s | 146.439021s | - |
| slice35 representative (p11_t00 first_bad_checksum) | `slice58-slice35-representative` | Pass | 0 | 1 | 32.630585s | 83.769584s | - |
| slice36 representative (p12_t00 first_bad_checksum) | `slice58-slice36-representative` | Pass | 0 | 1 | 75.00544s | 141.482612s | - |
| slice37 representative (p12_t00 first_accepted) | `slice58-slice37-representative` | Pass | 0 | 1 | 87.743324s | 127.700157s | - |
| slice38 representative (p13_t00 first_bad_checksum) | `slice58-slice38-representative` | Pass | 0 | 1 | 42.721172s | 100.832978s | - |
| slice39 representative (p14_t00 first_bad_checksum) | `slice58-slice39-representative` | Pass | 0 | 1 | 37.788086s | 95.143508s | - |
| slice47 representative (p15_t00 first_bad_checksum) | `slice58-slice47-representative` | Pass | 0 | 1 | 67.08463s | 205.048872s | - |
| slice48 representative (p01_t08 first_bad_checksum) | `slice58-slice48-representative` | Pass | 0 | 1 | 31.596735s | 99.229061s | - |
| slice49 representative (p04_t14 first_bad_checksum) | `slice58-slice49-representative` | Pass | 0 | 1 | 72.70236s | 194.974961s | - |
| slice50 representative (p22_t00 first_accepted) | `slice58-slice50-representative` | Pass | 0 | 1 | 128.46144s | 200.80975s | - |
| slice51 representative (p03_t19 accepted_declared_length) | `slice58-slice51-representative` | Pass | 0 | 1 | 219.56783s | 280.537834s | - |
| slice52 representative (p11_t13 first_accepted) | `slice58-slice52-representative` | Pass | 0 | 1 | 82.59395s | 124.814702s | - |
| slice53 representative (p12_t12 first_accepted) | `slice58-slice53-representative` | Pass | 0 | 1 | 125.96748s | 354.357694s | - |
| slice54 representative (p13_t11 first_accepted) | `slice58-slice54-representative` | Pass | 0 | 1 | 195.58356s | 311.048049s | - |
| slice55 representative (p14_t10 first_accepted) | `slice58-slice55-representative` | Pass | 0 | 1 | 83.497314s | 122.709271s | - |
| slice56 representative (p15_t09 first_accepted) | `slice58-slice56-representative` | Pass | 0 | 1 | 128.92712s | 253.940927s | - |
| slice57 representative (p17_t07 first_accepted) | `slice58-slice57-representative` | Pass | 0 | 1 | 229.47899s | 356.108191s | - |

pass 判定は exit 0、runner verdict pass、harnesses_matched=1、failed checks 0、raw log の `VERIFICATION:- SUCCESSFUL`、Verification Time 300秒以内をすべて満たす場合だけである。shell wall には compile/loading を含むため、Verification Time と区別する。zero-match、multi-match、external stop、timeout、OOM、inconclusive、solver crash、infrastructure failure、unwinding assertion failure は Pass にしない。

## cost policy

cost spike 候補または external timeout がある: `slice58-p04-t06-first-accepted`。切り分け結果は cost-isolation メモと lane ledger を参照する。solver 変更は行っていない。

### rerun の切り分け

- `slice58-slice51-representative`: 初回 NotRun/Resource Limit / external CBMC timeout（failed checks=None/None、VT=-s）、最終 Pass。初回 artifact は `*.attempt1-fail.*` として保存
- `slice58-slice52-representative`: 初回 NotRun/Resource Limit / external CBMC timeout（failed checks=None/None、VT=-s）、最終 Pass。初回 artifact は `*.attempt1-fail.*` として保存
- `slice58-slice55-representative`: 初回 NotRun/Resource Limit / external CBMC timeout（failed checks=None/None、VT=-s）、最終 Pass。初回 artifact は `*.attempt1-fail.*` として保存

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

Kani lane と native lane は measurement surface を commit 済み HEAD に固定して実行した。slice58 formal proof row の distinct target HEAD は ['12e1723c40f19abf519cd7feb0d610d68b67e81e'] である。evidence/docs-only commit 後の final head は自分自身の log に埋め込めないため、「final HEAD で実行した」とは記録しない。measurement surface diff の確認結果は `slice58-measurement-surface.md` に記録する。mutation mutant だけは意図的な dirty-worktree measurement であり、baseline/revert/mutant を混同しない。mutation 以外で dirty measurement と記録された row: ['slice58-postrevert-p18-t06-first-accepted', 'slice58-cost-solo-p04-t06-first-accepted']。

## 環境と直列性

各 Kani lane は `KANI_JOBS=1` で実行した。全 lane を serial（KANI_JOBS=1・同時1 stream）で実行した。freeze 時の WSL precheck（`slice58-wsl-precheck.txt`）では WSL は 31 GiB 中 available 約30 GiB で競合 Kani lane は観測されなかったが、lane 実行中に audio-lens リポジトリの al-media Kani lane（cbmc 1 stream、synvelis とは別 product の検証）の併走を process 一覧で確認した。併走時間帯に重い regression leg 3件が external CBMC timeout（300 秒 process budget 超過）で NotRun となり、solo rerun で Pass した。新規57 child は併走の影響を受けず全件 Pass で、p04_t06 first_accepted のみ Verification Time 283.4 秒の境界近傍観測があり cost-isolation メモで solo rerun（77.6 秒）との比較を記録した。他 lane との干渉による timeout・cost spike の有無は actual verdict に従う。各 artifact の `.process.jsonl.gz` に process tree、sampled RSS、external timeout の有無を残した。sampled RSS は exact peak ではない。slice58 lane の最大 sampled tree RSS は 6201524 KiB、最大 sampled CBMC RSS は 4168260 KiB だった。runner observability（内蔵 peak memory、詳細 cause classifier）は lease 外残件である。

## 残件

- K-GJ-01 全域は Required / NotRun。T=1〜T=5 の short-tail と T=16〜T=18 の header-only 残り、T=20〜T=24 の second-frame 領域に残余 parent がある。T=6 系列は本 slice で完結（全件 Pass 時）、T=7 系列は slice57（PR #991、merge 済み）、T=9 系列は slice56（PR #990、merge 済み）、T=10 系列は slice55（PR #989、merge 済み）、T=11 系列は slice54（PR #988、merge 済み）、T=12 系列は slice53（PR #987、merge 済み）、T=13 系列は slice52（PR #985、merge 済み）、T=19 系列は slice51（PR #984、merge 済み）、T=0 系列は slice50（PR #981、merge 済み）、T=14 系列は slice49（PR #980、merge 済み）、T=8 系列は slice48（PR #979、merge 済み）、T=15 系列は slice34 で完結済み。
- 19 parent は medium cost risk であり、300秒境界近傍または timeout が出た場合の再発リスクは actual verdict に従って残る。
- slice37 で採用済みの p12_t00 accepted kissat は solver-specific cost への既存依存であり、slice58 では変更していない。
- coverage baseline は slice57 merged coverage（755 rows・550 Pass / 205 Required-or-NotRun / 0 Fail）で再計上済み。target audit の freeze 記録は merge 済み origin/main 6d57971f のものとして保持する。
- cost 支配因は未確定であり、runner の solver 入口、cause classifier、exact peak memory 計測は lease 外の整備残件である。
- docs index は Coordinator が統合時に整備する。
- 全域 Sync Commit は K-GJ-01 が全域 Pass しない限り更新しない。

# slice59 report — K-GJ-01 gateway replay proof decomposition (T=5 series completion)

生成時刻: 2026-12-13T17:27:44.359849Z

## 対象と保証範囲

slice59 では、fixed-length short-tail（`T < 16`）の残り20 parent `trailing::p19::t05`（n=44）から `trailing::p00::t05`（n=25）まで全20件（いずれも medium cost risk）を、既存 `short_tail_outcomes!` macro invocation の追加だけで first outcome shard へ coverage-preserving に分解した。T=5 系列（P00〜P19）の残り全件であり、分解・直接 Pass 済みの parent はない。本 slice の60 child がすべて Pass すれば T=5 系列は slice34 の T=15 系列、slice48 の T=8 系列、slice49 の T=14 系列、slice50 の T=0 系列、slice51 の T=19 header-only 系列、slice52 の T=13 系列、slice53 の T=12 系列、slice54 の T=11 系列、slice55 の T=10 系列、slice56 の T=9 系列、slice57 の T=7 系列、slice58 の T=6 系列に続く完結系列となる。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。solver attribute、solver 導入、runner solver 入口変更はない。

slice58（PR #1010、T=6 系列）は merge 済みであり、本 slice は merge 後の origin/main ebc1c1ba（PR #1010 merge）を直接 base として lane を実行した。対象 parent は重複しない。coverage baseline は slice58 coverage audit の merged coverage（793行・607 Pass / 186 Required-or-NotRun / 0 Fail、PR #1010 時点）をそのまま引き継ぐ。

K-GJ-01 全域、44 byte 超、cap 近傍、allocation failure、file/FS/recovery、Authorization/Recovery、製品全体保証、全域 Sync Commit はこの slice の保証範囲外である。今回の保証は固定長入力の short-tail outcome shard と selective regression に限る。

## verdict 要約

- 新規60 child: 60 Pass / 0 Fail / 0 NotRun-or-Missing。
- coverage accounting: 833 rows・667 Pass / 166 Required-or-NotRun / 0 Fail（全件 Pass 時の期待は833 rows・667 Pass / 166 Required-or-NotRun / 0 Fail）。
- mutation: killed（native detected=yes, Kani detected=yes, byte_equal=yes, post native exit=0, post Kani=passed）。
- production `journal.rs` 恒久 diff: なし。mutation 用の一時 diff だけを使い、byte-exact revert を確認対象とする。
- regression missing: 0、regression non-Pass: 0。
- lane ledger と raw log/exit artifact の機械一致 mismatch: 0。

## coverage accounting

baseline は slice58 coverage audit の merged coverage 793 rows・607 Pass / 186 Required-or-NotRun / 0 Fail（PR #1010 時点）を直接使う。slice59 の対象選定と freeze は merge 済み origin/main ebc1c1ba で実施した。新たな historical artifact correction はない。

親20行を外し子60行を加える。actual verdict に従う merged coverage は 833 rows・667 Pass / 166 Required-or-NotRun / 0 Fail で、short-tail Required/NotRun は 87 件、header-only（T16〜T19 fixed-length parent）Required/NotRun は 20 件である。親/子/diagnostic run、solo rerun、control、solver probe、mutation run は coverage に二重計上しない。

## Kani lane

| lane | receipt | verdict | exit | matched | Verification Time | shell wall | cause |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| new p19_t05 first_bad_checksum | `slice59-p19-t05-first-bad-checksum` | Pass | 0 | 1 | 166.49213s | 279.391712s | - |
| new p19_t05 first_sequence_gap | `slice59-p19-t05-first-sequence-gap` | Pass | 0 | 1 | 45.92641s | 142.619979s | - |
| new p19_t05 first_accepted | `slice59-p19-t05-first-accepted` | Pass | 0 | 1 | 113.990074s | 179.934137s | - |
| new p18_t05 first_bad_checksum | `slice59-p18-t05-first-bad-checksum` | Pass | 0 | 1 | 41.022285s | 93.287809s | - |
| new p18_t05 first_sequence_gap | `slice59-p18-t05-first-sequence-gap` | Pass | 0 | 1 | 64.78084s | 121.17329s | - |
| new p18_t05 first_accepted | `slice59-p18-t05-first-accepted` | Pass | 0 | 1 | 248.33517s | 344.951535s | - |
| new p17_t05 first_bad_checksum | `slice59-p17-t05-first-bad-checksum` | Pass | 0 | 1 | 62.684357s | 388.779528s | - |
| new p17_t05 first_sequence_gap | `slice59-p17-t05-first-sequence-gap` | Pass | 0 | 1 | 49.626575s | 115.142051s | - |
| new p17_t05 first_accepted | `slice59-p17-t05-first-accepted` | Pass | 0 | 1 | 203.33365s | 281.940561s | - |
| new p16_t05 first_bad_checksum | `slice59-p16-t05-first-bad-checksum` | Pass | 0 | 1 | 120.50011s | 301.231125s | - |
| new p16_t05 first_sequence_gap | `slice59-p16-t05-first-sequence-gap` | Pass | 0 | 1 | 71.5705s | 284.313796s | - |
| new p16_t05 first_accepted | `slice59-p16-t05-first-accepted` | Pass | 0 | 1 | 96.67678s | 142.22537s | - |
| new p15_t05 first_bad_checksum | `slice59-p15-t05-first-bad-checksum` | Pass | 0 | 1 | 55.42226s | 504.956243s | - |
| new p15_t05 first_sequence_gap | `slice59-p15-t05-first-sequence-gap` | Pass | 0 | 1 | 40.389145s | 101.142127s | - |
| new p15_t05 first_accepted | `slice59-p15-t05-first-accepted` | Pass | 0 | 1 | 123.68905s | 187.536128s | - |
| new p14_t05 first_bad_checksum | `slice59-p14-t05-first-bad-checksum` | Pass | 0 | 1 | 42.72635s | 117.536914s | - |
| new p14_t05 first_sequence_gap | `slice59-p14-t05-first-sequence-gap` | Pass | 0 | 1 | 42.18747s | 101.062352s | - |
| new p14_t05 first_accepted | `slice59-p14-t05-first-accepted` | Pass | 0 | 1 | 96.08463s | 139.801336s | - |
| new p13_t05 first_bad_checksum | `slice59-p13-t05-first-bad-checksum` | Pass | 0 | 1 | 35.92568s | 95.026491s | - |
| new p13_t05 first_sequence_gap | `slice59-p13-t05-first-sequence-gap` | Pass | 0 | 1 | 37.467396s | 93.699696s | - |
| new p13_t05 first_accepted | `slice59-p13-t05-first-accepted` | Pass | 0 | 1 | 205.07143s | 290.199822s | - |
| new p12_t05 first_bad_checksum | `slice59-p12-t05-first-bad-checksum` | Pass | 0 | 1 | 93.08637s | 230.440608s | - |
| new p12_t05 first_sequence_gap | `slice59-p12-t05-first-sequence-gap` | Pass | 0 | 1 | 55.063927s | 193.705089s | - |
| new p12_t05 first_accepted | `slice59-p12-t05-first-accepted` | Pass | 0 | 1 | 191.48634s | 280.230527s | - |
| new p11_t05 first_bad_checksum | `slice59-p11-t05-first-bad-checksum` | Pass | 0 | 1 | 56.7206s | 335.393247s | - |
| new p11_t05 first_sequence_gap | `slice59-p11-t05-first-sequence-gap` | Pass | 0 | 1 | 33.924507s | 89.132876s | - |
| new p11_t05 first_accepted | `slice59-p11-t05-first-accepted` | Pass | 0 | 1 | 84.97132s | 146.700251s | - |
| new p10_t05 first_bad_checksum | `slice59-p10-t05-first-bad-checksum` | Pass | 0 | 1 | 41.7078s | 98.486288s | - |
| new p10_t05 first_sequence_gap | `slice59-p10-t05-first-sequence-gap` | Pass | 0 | 1 | 38.35024s | 114.338864s | - |
| new p10_t05 first_accepted | `slice59-p10-t05-first-accepted` | Pass | 0 | 1 | 90.30099s | 162.739654s | - |
| new p09_t05 first_bad_checksum | `slice59-p09-t05-first-bad-checksum` | Pass | 0 | 1 | 30.915611s | 92.872991s | - |
| new p09_t05 first_sequence_gap | `slice59-p09-t05-first-sequence-gap` | Pass | 0 | 1 | 36.308945s | 87.36601s | - |
| new p09_t05 first_accepted | `slice59-p09-t05-first-accepted` | Pass | 0 | 1 | 90.38951s | 144.882932s | - |
| new p08_t05 first_bad_checksum | `slice59-p08-t05-first-bad-checksum` | Pass | 0 | 1 | 29.333818s | 81.828112s | - |
| new p08_t05 first_sequence_gap | `slice59-p08-t05-first-sequence-gap` | Pass | 0 | 1 | 30.229635s | 82.066441s | - |
| new p08_t05 first_accepted | `slice59-p08-t05-first-accepted` | Pass | 0 | 1 | 70.82941s | 126.636467s | - |
| new p07_t05 first_bad_checksum | `slice59-p07-t05-first-bad-checksum` | Pass | 0 | 1 | 29.263262s | 80.052698s | - |
| new p07_t05 first_sequence_gap | `slice59-p07-t05-first-sequence-gap` | Pass | 0 | 1 | 29.19919s | 79.997073s | - |
| new p07_t05 first_accepted | `slice59-p07-t05-first-accepted` | Pass | 0 | 1 | 63.678165s | 118.464379s | - |
| new p06_t05 first_bad_checksum | `slice59-p06-t05-first-bad-checksum` | Pass | 0 | 1 | 27.764544s | 78.905549s | - |
| new p06_t05 first_sequence_gap | `slice59-p06-t05-first-sequence-gap` | Pass | 0 | 1 | 27.983131s | 79.148283s | - |
| new p06_t05 first_accepted | `slice59-p06-t05-first-accepted` | Pass | 0 | 1 | 64.29271s | 118.951826s | - |
| new p05_t05 first_bad_checksum | `slice59-p05-t05-first-bad-checksum` | Pass | 0 | 1 | 32.880665s | 87.502852s | - |
| new p05_t05 first_sequence_gap | `slice59-p05-t05-first-sequence-gap` | Pass | 0 | 1 | 27.087442s | 80.979268s | - |
| new p05_t05 first_accepted | `slice59-p05-t05-first-accepted` | Pass | 0 | 1 | 62.016922s | 116.227926s | - |
| new p04_t05 first_bad_checksum | `slice59-p04-t05-first-bad-checksum` | Pass | 0 | 1 | 25.27262s | 75.62097s | - |
| new p04_t05 first_sequence_gap | `slice59-p04-t05-first-sequence-gap` | Pass | 0 | 1 | 25.896757s | 76.362166s | - |
| new p04_t05 first_accepted | `slice59-p04-t05-first-accepted` | Pass | 0 | 1 | 65.41674s | 120.368822s | - |
| new p03_t05 first_bad_checksum | `slice59-p03-t05-first-bad-checksum` | Pass | 0 | 1 | 24.444403s | 75.018304s | - |
| new p03_t05 first_sequence_gap | `slice59-p03-t05-first-sequence-gap` | Pass | 0 | 1 | 24.991648s | 75.035875s | - |
| new p03_t05 first_accepted | `slice59-p03-t05-first-accepted` | Pass | 0 | 1 | 54.39019s | 108.034218s | - |
| new p02_t05 first_bad_checksum | `slice59-p02-t05-first-bad-checksum` | Pass | 0 | 1 | 23.369629s | 73.588524s | - |
| new p02_t05 first_sequence_gap | `slice59-p02-t05-first-sequence-gap` | Pass | 0 | 1 | 23.529787s | 73.878695s | - |
| new p02_t05 first_accepted | `slice59-p02-t05-first-accepted` | Pass | 0 | 1 | 50.686337s | 103.785169s | - |
| new p01_t05 first_bad_checksum | `slice59-p01-t05-first-bad-checksum` | Pass | 0 | 1 | 23.137247s | 73.451545s | - |
| new p01_t05 first_sequence_gap | `slice59-p01-t05-first-sequence-gap` | Pass | 0 | 1 | 23.185345s | 73.374878s | - |
| new p01_t05 first_accepted | `slice59-p01-t05-first-accepted` | Pass | 0 | 1 | 47.97644s | 101.028268s | - |
| new p00_t05 first_bad_checksum | `slice59-p00-t05-first-bad-checksum` | Pass | 0 | 1 | 21.18008s | 71.316819s | - |
| new p00_t05 first_sequence_gap | `slice59-p00-t05-first-sequence-gap` | Pass | 0 | 1 | 21.677755s | 71.517083s | - |
| new p00_t05 first_accepted | `slice59-p00-t05-first-accepted` | Pass | 0 | 1 | 21.724924s | 71.522329s | - |
| len00 single regression | `slice59-exact-len00-single` | Pass | 0 | 1 | 0.409886s | 47.860235s | - |
| len01 single regression | `slice59-exact-len01-single` | Pass | 0 | 1 | 0.404761s | 48.004091s | - |
| bad header regression | `slice59-bad-header` | Pass | 0 | 1 | 10.240208s | 58.806363s | - |
| incomplete first regression | `slice59-incomplete-first` | Pass | 0 | 1 | 10.720589s | 59.275369s | - |
| K-GJ-02 regression | `slice59-kgj02` | Pass | 0 | 1 | 50.108406s | 108.775735s | - |
| K-GJ-03 regression | `slice59-kgj03` | Pass | 0 | 1 | 31.92148s | 90.021355s | - |
| class outcome regression | `slice59-class-p00-bad-checksum` | Pass | 0 | 1 | 25.642982s | 85.172948s | - |
| p11 accepted representative | `slice59-regression-p11-t00-first-accepted` | Pass | 0 | 1 | 117.59216s | 192.757075s | - |
| p05 accepted representative | `slice59-regression-p05-t08-first-accepted` | Pass | 0 | 1 | 64.90588s | 128.76331s | - |
| p08 accepted representative | `slice59-regression-p08-t14-first-accepted` | Pass | 0 | 1 | 76.14709s | 133.311987s | - |
| p12 bad checksum solver-boundary regression | `slice59-regression-p12-t00-first-bad-checksum` | Pass | 0 | 1 | 32.862694s | 84.690043s | - |
| p12 sequence gap solver-boundary regression | `slice59-regression-p12-t00-first-sequence-gap` | Pass | 0 | 1 | 33.72323s | 86.171459s | - |
| p12 accepted solver-boundary regression | `slice59-regression-p12-t00-first-accepted` | Pass | 0 | 1 | 72.047554s | 127.878244s | - |
| slice20 representative (p20_t04 first_bad_checksum) | `slice59-slice20-representative` | Pass | 0 | 1 | 49.233013s | 104.145109s | - |
| slice21 representative (p00_t16 accepted_declared_length) | `slice59-slice21-representative` | Pass | 0 | 1 | 45.695732s | 125.26442s | - |
| slice22 representative (p01_t17 accepted_bad_version) | `slice59-slice22-representative` | Pass | 0 | 1 | 90.68989s | 148.275295s | - |
| slice23 representative (p05_t07 first_sequence_gap) | `slice59-slice23-representative` | Pass | 0 | 1 | 29.625072s | 84.941263s | - |
| slice24 representative (p01_t00 first_bad_checksum) | `slice59-slice24-representative` | Pass | 0 | 1 | 24.70686s | 79.938939s | - |
| slice25 representative (p02_t00 first_accepted) | `slice59-slice25-representative` | Pass | 0 | 1 | 57.528046s | 219.099273s | - |
| slice26 representative (class payload24 accepted) | `slice59-slice26-representative` | Pass | 0 | 1 | 194.57092s | 265.347514s | - |
| slice27 representative (p03_t00 first_accepted) | `slice59-slice27-representative` | Pass | 0 | 1 | 160.87071s | 248.958627s | - |
| slice28 representative (p04_t00 first_bad_checksum) | `slice59-slice28-representative` | Pass | 0 | 1 | 25.923561s | 85.407527s | - |
| slice29 representative (p05_t00 first_bad_checksum) | `slice59-slice29-representative` | Pass | 0 | 1 | 28.311295s | 79.093701s | - |
| slice30 representative (p06_t00 first_bad_checksum) | `slice59-slice30-representative` | Pass | 0 | 1 | 73.845215s | 129.941679s | - |
| slice31 representative (p07_t00 first_bad_checksum) | `slice59-slice31-representative` | Pass | 0 | 1 | 39.524498s | 97.903539s | - |
| slice32 representative (p08_t00 first_bad_checksum) | `slice59-slice32-representative` | Pass | 0 | 1 | 43.561516s | 158.1277s | - |
| slice33 representative (p09_t00 first_bad_checksum) | `slice59-slice33-representative` | Pass | 0 | 1 | 61.02819s | 142.801707s | - |
| slice34 representative (p10_t00 first_bad_checksum) | `slice59-slice34-representative` | Pass | 0 | 1 | 202.99426s | 323.228864s | - |
| slice35 representative (p11_t00 first_bad_checksum) | `slice59-slice35-representative` | Pass | 0 | 1 | 130.73413s | 269.546089s | - |
| slice36 representative (p12_t00 first_bad_checksum) | `slice59-slice36-representative` | Pass | 0 | 1 | 118.60863s | 171.614385s | - |
| slice37 representative (p12_t00 first_accepted) | `slice59-slice37-representative` | Pass | 0 | 1 | 126.20459s | 204.385767s | - |
| slice38 representative (p13_t00 first_bad_checksum) | `slice59-slice38-representative` | Pass | 0 | 1 | 96.91425s | 242.19967s | - |
| slice39 representative (p14_t00 first_bad_checksum) | `slice59-slice39-representative` | Pass | 0 | 1 | 87.8561s | 219.552387s | - |
| slice47 representative (p15_t00 first_bad_checksum) | `slice59-slice47-representative` | Pass | 0 | 1 | 58.385155s | 196.099956s | - |
| slice48 representative (p01_t08 first_bad_checksum) | `slice59-slice48-representative` | Pass | 0 | 1 | 28.02759s | 84.224057s | - |
| slice49 representative (p04_t14 first_bad_checksum) | `slice59-slice49-representative` | Pass | 0 | 1 | 47.103134s | 103.568451s | - |
| slice50 representative (p22_t00 first_accepted) | `slice59-slice50-representative` | Pass | 0 | 1 | 227.40265s | 314.429855s | - |
| slice51 representative (p03_t19 accepted_declared_length) | `slice59-slice51-representative` | Pass | 0 | 1 | 160.37187s | 210.37611s | - |
| slice52 representative (p11_t13 first_accepted) | `slice59-slice52-representative` | Pass | 0 | 1 | 125.67603s | 249.07578s | - |
| slice53 representative (p12_t12 first_accepted) | `slice59-slice53-representative` | Pass | 0 | 1 | 93.38307s | 158.129819s | - |
| slice54 representative (p13_t11 first_accepted) | `slice59-slice54-representative` | Pass | 0 | 1 | 89.888306s | 158.737991s | - |
| slice55 representative (p14_t10 first_accepted) | `slice59-slice55-representative` | Pass | 0 | 1 | 85.336555s | 144.514698s | - |
| slice56 representative (p15_t09 first_accepted) | `slice59-slice56-representative` | Pass | 0 | 1 | 90.35455s | 148.525151s | - |
| slice57 representative (p17_t07 first_accepted) | `slice59-slice57-representative` | Pass | 0 | 1 | 94.64055s | 153.02094s | - |
| slice58 representative (p18_t06 first_accepted) | `slice59-slice58-representative` | Pass | 0 | 1 | 95.832504s | 155.100003s | - |

pass 判定は exit 0、runner verdict pass、harnesses_matched=1、failed checks 0、raw log の `VERIFICATION:- SUCCESSFUL`、Verification Time 300秒以内をすべて満たす場合だけである。shell wall には compile/loading を含むため、Verification Time と区別する。zero-match、multi-match、external stop、timeout、OOM、inconclusive、solver crash、infrastructure failure、unwinding assertion failure は Pass にしない。

## cost policy

初回実行で非 Pass 判定となった lane を artifact 保存のうえ serial で再実行し、dedup 後の verdict はすべて Pass である。対象は `slice59-p16-t05-first-accepted`（初回 Resource Limit / external CBMC timeout）、`slice59-p14-t05-first-accepted`（初回 Resource Limit / external CBMC timeout）、`slice59-slice51-representative`（初回 Resource Limit / external CBMC timeout）。再実行の Verification Time は 96.1〜160.4 秒 で 300 秒 budget を下回り、cost spike は再現しなかった。control 比較、solver probe、予防的 solver 変更はない。

### rerun の切り分け

- `slice59-p16-t05-first-accepted`: 初回 NotRun/Resource Limit / external CBMC timeout（failed checks=None/None、VT=-）、最終 Pass。初回 artifact は `*.attempt1-fail.*` として保存
- `slice59-p14-t05-first-accepted`: 初回 NotRun/Resource Limit / external CBMC timeout（failed checks=None/None、VT=-）、最終 Pass。初回 artifact は `*.attempt1-fail.*` として保存
- `slice59-slice51-representative`: 初回 NotRun/Resource Limit / external CBMC timeout（failed checks=None/None、VT=-）、最終 Pass。初回 artifact は `*.attempt1-fail.*` として保存

coverage/lane 集計は dedup 後の最終 verdict のみを使い、初回非 Pass 行は rerun 記録として JSONL に残る。

default CaDiCaL を canonical とし、新規 child へ予防的な kissat は付けていない。slice59 でも kissat 等の solver 変更を全面的に禁止する。direct cargo/kani や direct `--solver` probe は auxiliary であり、coverage や canonical verdict には使わない。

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

mutation id は `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE59`。accepted record payload copy を empty slice へ変え、native oracle と `trailing::outcomes::p19_t05::first_accepted` selective Kani で検出を確認する。verdict、hash、diff artifact、post-revert rerun は `mutation-runs.jsonl`・`slice59-payload-copy-mutation.diff`・`slice59-mutation-native*.log.gz`・対象 Kani artifact を正本とする。

## lane ledger / evidence integrity

lane ledger は `slice59-lane-ledger.md`、機械照合結果は `slice59-lane-audit.json` にある。全 Kani lane について ledger verdict、JSONL row、raw log artifact SHA-256、exit artifact integer、OS/arch、開始/終了 HEAD を照合し、mismatch は 0 件である。未実行 lane は Pass にせず Missing/NotRun として残す。evidence は文字列置換や stale log から作らず、実 lane 実行の raw artifact と JSONL から機械抽出した。抽出スクリプトは `slice59-finalize.py`、入力は `formal-proof-runs.jsonl`、`mutation-runs.jsonl`、各 `.log.gz`/`.exit`/`.metadata.json` である。

## fixed-point / dirty-worktree measurement

Kani lane と native lane は measurement surface を commit 済み HEAD に固定して実行した。slice59 formal proof row の distinct target HEAD は ['4463e386992d05e6338804520e58df3475bc684a'] である。evidence/docs-only commit 後の final head は自分自身の log に埋め込めないため、「final HEAD で実行した」とは記録しない。measurement surface diff の確認結果は `slice59-measurement-surface.md` に記録する。mutation mutant だけは意図的な dirty-worktree measurement であり、baseline/revert/mutant を混同しない。mutation 以外で dirty measurement と記録された row: ['slice59-postrevert-p19-t05-first-accepted']。

## 環境と直列性

各 Kani lane は `KANI_JOBS=1` で実行した。全 lane を serial（KANI_JOBS=1・同時1 stream）で実行した。freeze 時の WSL precheck（`slice59-wsl-precheck.txt`）で WSL available memory と top RSS を記録する。lane 開始前に他 worktree の cargo-kani/cbmc プロセスがないことを確認し、machine を完走まで保持した。併走・timeout・cost の有無は actual verdict と各 process artifact に従う。各 artifact の `.process.jsonl.gz` に process tree、sampled RSS、external timeout の有無を残した。sampled RSS は exact peak ではない。slice59 lane の最大 sampled tree RSS は 6554304 KiB、最大 sampled CBMC RSS は 4158756 KiB だった。runner observability（内蔵 peak memory、詳細 cause classifier）は lease 外残件である。

## 残件

- K-GJ-01 全域は Required / NotRun。T=1〜T=4 の short-tail と T=16〜T=18 の header-only 残り、T=20〜T=24 の second-frame 領域に残余 parent がある。T=5 系列は本 slice で完結（全件 Pass 時）、T=6 系列は slice58（PR #1010、merge 済み）、T=7 系列は slice57（PR #991、merge 済み）、T=9 系列は slice56（PR #990、merge 済み）、T=10 系列は slice55（PR #989、merge 済み）、T=11 系列は slice54（PR #988、merge 済み）、T=12 系列は slice53（PR #987、merge 済み）、T=13 系列は slice52（PR #985、merge 済み）、T=19 系列は slice51（PR #984、merge 済み）、T=0 系列は slice50（PR #981、merge 済み）、T=14 系列は slice49（PR #980、merge 済み）、T=8 系列は slice48（PR #979、merge 済み）、T=15 系列は slice34 で完結済み。
- 20 parent は medium cost risk であり、300秒境界近傍または timeout が出た場合の再発リスクは actual verdict に従って残る。
- slice37 で採用済みの p12_t00 accepted kissat は solver-specific cost への既存依存であり、slice59 では変更していない。
- coverage baseline は slice58 merged coverage（793 rows・607 Pass / 186 Required-or-NotRun / 0 Fail）で再計上済み。target audit の freeze 記録は merge 済み origin/main ebc1c1ba のものとして保持する。
- cost 支配因は未確定であり、runner の solver 入口、cause classifier、exact peak memory 計測は lease 外の整備残件である。
- docs index は Coordinator が統合時に整備する。
- 全域 Sync Commit は K-GJ-01 が全域 Pass しない限り更新しない。

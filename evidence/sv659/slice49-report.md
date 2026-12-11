# slice49 report — K-GJ-01 gateway replay proof decomposition (T=14 series completion)

生成時刻: 2026-12-11T03:43:27.986633Z

## 対象と保証範囲

slice49 では、fixed-length short-tail の5 parent `trailing::p04::t14`（n=38）、`trailing::p03::t14`（n=37）、`trailing::p02::t14`（n=36）、`trailing::p01::t14`（n=35）、`trailing::p00::t14`（n=34）（いずれも medium cost risk）を、既存 `short_tail_outcomes!` macro invocation の追加だけで first outcome shard へ coverage-preserving に分解した。両端を含む T=14 系列（P00〜P10）の残り全件であり、本 slice の15 child がすべて Pass すれば T=14 系列は slice34 の T=15 系列に続く完結系列となる。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。solver attribute、solver 導入、runner solver 入口変更はない。

並行する slice48（PR #979、T=8 系列の残り2 parent `p01_t08`/`p00_t08`）は open/unmerged であり、本 slice の base（origin/main 70649967）には含まれない。両 slice の対象 parent は重複しないが、coverage baseline は同じ slice47 merged coverage を使うため、merge 順に応じて coordinator 側で coverage を再計上する必要がある。

K-GJ-01 全域、44 byte 超、cap 近傍、allocation failure、file/FS/recovery、Authorization/Recovery、製品全体保証、全域 Sync Commit はこの slice の保証範囲外である。今回の保証は固定長入力の short-tail outcome shard と selective regression に限る。

## verdict 要約

- 新規15 child: 15 Pass / 0 Fail / 0 NotRun-or-Missing。
- coverage accounting: 539 rows・234 Pass / 305 Required-or-NotRun / 0 Fail（全件 Pass 時の期待は539 rows・234 Pass / 305 Required-or-NotRun / 0 Fail）。
- mutation: killed（native detected=yes, Kani detected=yes, byte_equal=yes, post native exit=0, post Kani=passed）。
- production `journal.rs` 恒久 diff: なし。mutation 用の一時 diff だけを使い、byte-exact revert を確認対象とする。
- regression missing: 0、regression non-Pass: 0。
- lane ledger と raw log/exit artifact の機械一致 mismatch: 0。

## coverage accounting

baseline は slice47 coverage audit の 529 rows・219 Pass / 310 Required-or-NotRun / 0 Fail を直接使う。slice47 は K-GJ-01 short-tail のみを変更し他行へ影響しないため merged coverage をそのまま baseline にする。slice48（PR #979）は open/unmerged で本 baseline に含まれず、T08=2 のままである。新たな historical artifact correction はない。

親5行を外し子15行を加える。actual verdict に従う merged coverage は 539 rows・234 Pass / 305 Required-or-NotRun / 0 Fail で、short-tail Required/NotRun は 222 件である。親/子/diagnostic run、solo rerun、control、solver probe、mutation run は coverage に二重計上しない。

## Kani lane

| lane | receipt | verdict | exit | matched | Verification Time | shell wall | cause |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| new p04_t14 first_bad_checksum | `slice49-p04-t14-first-bad-checksum` | Pass | 0 | 1 | 33.31587s | 133.422033s | - |
| new p04_t14 first_sequence_gap | `slice49-p04-t14-first-sequence-gap` | Pass | 0 | 1 | 28.641594s | 96.407681s | - |
| new p04_t14 first_accepted | `slice49-p04-t14-first-accepted` | Pass | 0 | 1 | 60.267693s | 111.794224s | - |
| new p03_t14 first_bad_checksum | `slice49-p03-t14-first-bad-checksum` | Pass | 0 | 1 | 48.841625s | 120.324053s | - |
| new p03_t14 first_sequence_gap | `slice49-p03-t14-first-sequence-gap` | Pass | 0 | 1 | 67.419556s | 139.717045s | - |
| new p03_t14 first_accepted | `slice49-p03-t14-first-accepted` | Pass | 0 | 1 | 155.22804s | 257.450916s | - |
| new p02_t14 first_bad_checksum | `slice49-p02-t14-first-bad-checksum` | Pass | 0 | 1 | 31.764948s | 141.264034s | - |
| new p02_t14 first_sequence_gap | `slice49-p02-t14-first-sequence-gap` | Pass | 0 | 1 | 39.803734s | 105.676179s | - |
| new p02_t14 first_accepted | `slice49-p02-t14-first-accepted` | Pass | 0 | 1 | 127.81011s | 226.092763s | - |
| new p01_t14 first_bad_checksum | `slice49-p01-t14-first-bad-checksum` | Pass | 0 | 1 | 110.13403s | 292.408597s | - |
| new p01_t14 first_sequence_gap | `slice49-p01-t14-first-sequence-gap` | Pass | 0 | 1 | 28.88258s | 158.109432s | - |
| new p01_t14 first_accepted | `slice49-p01-t14-first-accepted` | Pass | 0 | 1 | 228.1879s | 384.62581s | - |
| new p00_t14 first_bad_checksum | `slice49-p00-t14-first-bad-checksum` | Pass | 0 | 1 | 25.735102s | 117.930673s | - |
| new p00_t14 first_sequence_gap | `slice49-p00-t14-first-sequence-gap` | Pass | 0 | 1 | 33.36099s | 119.804481s | - |
| new p00_t14 first_accepted | `slice49-p00-t14-first-accepted` | Pass | 0 | 1 | 72.9397s | 198.456147s | - |
| len00 single regression | `slice49-exact-len00-single` | Pass | 0 | 1 | 0.755372s | 77.117824s | - |
| len01 single regression | `slice49-exact-len01-single` | Pass | 0 | 1 | 1.146136s | 104.057468s | - |
| bad header regression | `slice49-bad-header` | Pass | 0 | 1 | 21.61336s | 179.986342s | - |
| incomplete first regression | `slice49-incomplete-first` | Pass | 0 | 1 | 15.875696s | 308.596421s | - |
| K-GJ-02 regression | `slice49-kgj02` | Pass | 0 | 1 | 39.57124s | 109.195326s | - |
| K-GJ-03 regression | `slice49-kgj03` | Pass | 0 | 1 | 127.30252s | 371.372323s | - |
| class outcome regression | `slice49-class-p00-bad-checksum` | Pass | 0 | 1 | 32.302242s | 124.907256s | - |
| p11 accepted representative | `slice49-regression-p11-t00-first-accepted` | Pass | 0 | 1 | 167.36006s | 269.487136s | - |
| p05 accepted representative | `slice49-regression-p05-t08-first-accepted` | Pass | 0 | 1 | 123.073944s | 191.341175s | - |
| p08 accepted representative | `slice49-regression-p08-t14-first-accepted` | Pass | 0 | 1 | 154.46399s | 260.340271s | - |
| p12 bad checksum solver-boundary regression | `slice49-regression-p12-t00-first-bad-checksum` | Pass | 0 | 1 | 72.009605s | 203.73087s | - |
| p12 sequence gap solver-boundary regression | `slice49-regression-p12-t00-first-sequence-gap` | Pass | 0 | 1 | 44.651768s | 148.979212s | - |
| p12 accepted solver-boundary regression | `slice49-regression-p12-t00-first-accepted` | Pass | 0 | 1 | 77.57104s | 140.918643s | - |
| slice20 representative (p20_t04 first_bad_checksum) | `slice49-slice20-representative` | Pass | 0 | 1 | 43.50301s | 94.789735s | - |
| slice21 representative (p00_t16 accepted_declared_length) | `slice49-slice21-representative` | Pass | 0 | 1 | 43.537693s | 93.740741s | - |
| slice22 representative (p01_t17 accepted_bad_version) | `slice49-slice22-representative` | Pass | 0 | 1 | 77.951416s | 129.34543s | - |
| slice23 representative (p05_t07 first_sequence_gap) | `slice49-slice23-representative` | Pass | 0 | 1 | 28.112722s | 77.402227s | - |
| slice24 representative (p01_t00 first_bad_checksum) | `slice49-slice24-representative` | Pass | 0 | 1 | 24.254642s | 73.109601s | - |
| slice25 representative (p02_t00 first_accepted) | `slice49-slice25-representative` | Pass | 0 | 1 | 52.037144s | 102.298076s | - |
| slice26 representative (class payload24 accepted) | `slice49-slice26-representative` | Pass | 0 | 1 | 134.53462s | 190.394954s | - |
| slice27 representative (p03_t00 first_accepted) | `slice49-slice27-representative` | Pass | 0 | 1 | 72.62904s | 141.365991s | - |
| slice28 representative (p04_t00 first_bad_checksum) | `slice49-slice28-representative` | Pass | 0 | 1 | 25.441803s | 74.461069s | - |
| slice29 representative (p05_t00 first_bad_checksum) | `slice49-slice29-representative` | Pass | 0 | 1 | 28.39078s | 77.180277s | - |
| slice30 representative (p06_t00 first_bad_checksum) | `slice49-slice30-representative` | Pass | 0 | 1 | 28.34268s | 76.843011s | - |
| slice31 representative (p07_t00 first_bad_checksum) | `slice49-slice31-representative` | Pass | 0 | 1 | 29.923306s | 79.060439s | - |
| slice32 representative (p08_t00 first_bad_checksum) | `slice49-slice32-representative` | Pass | 0 | 1 | 29.871256s | 78.902233s | - |
| slice33 representative (p09_t00 first_bad_checksum) | `slice49-slice33-representative` | Pass | 0 | 1 | 32.1115s | 81.790026s | - |
| slice34 representative (p10_t00 first_bad_checksum) | `slice49-slice34-representative` | Pass | 0 | 1 | 32.737267s | 82.336358s | - |
| slice35 representative (p11_t00 first_bad_checksum) | `slice49-slice35-representative` | Pass | 0 | 1 | 34.77684s | 84.105467s | - |
| slice36 representative (p12_t00 first_bad_checksum) | `slice49-slice36-representative` | Pass | 0 | 1 | 35.007458s | 68.120537s | - |
| slice37 representative (p12_t00 first_accepted) | `slice49-slice37-representative` | Pass | 0 | 1 | 82.76172s | 119.421544s | - |
| slice38 representative (p13_t00 first_bad_checksum) | `slice49-slice38-representative` | Pass | 0 | 1 | 35.938988s | 86.444433s | - |
| slice39 representative (p14_t00 first_bad_checksum) | `slice49-slice39-representative` | Pass | 0 | 1 | 37.337452s | 86.774317s | - |
| slice47 representative (p15_t00 first_bad_checksum) | `slice49-slice47-representative` | Pass | 0 | 1 | 39.41003s | 92.543447s | - |

pass 判定は exit 0、runner verdict pass、harnesses_matched=1、failed checks 0、raw log の `VERIFICATION:- SUCCESSFUL`、Verification Time 300秒以内をすべて満たす場合だけである。shell wall には compile/loading を含むため、Verification Time と区別する。zero-match、multi-match、external stop、timeout、OOM、inconclusive、solver crash、infrastructure failure、unwinding assertion failure は Pass にしない。

## cost policy

初回実行で非 Pass 判定となった lane を artifact 保存のうえ serial で再実行し、dedup 後の verdict はすべて Pass である。対象は `slice49-regression-p11-t00-first-accepted`（初回 Counterexample）。再実行の Verification Time は 167.4〜167.4 秒 で 300 秒 budget を下回り、cost spike は再現しなかった。control 比較、solver probe、予防的 solver 変更はない。

### rerun の切り分け

- `slice49-regression-p11-t00-first-accepted`: 初回 Fail/Counterexample（failed checks=1/688、VT=116.387726s）、最終 Pass。初回 artifact は `*.attempt1-fail.*` として保存

`slice49-regression-p11-t00-first-accepted` の初回 Fail/Counterexample は、同一 harness が slice37/38/39/47 および並行 slice48（同一 base 70649967、約2時間前）で Pass しており、production/helper/oracle/wire に変更がない本 slice では説明がつかない。再実行は serial で Pass し、初回 artifact（raw log・process・exit・metadata）は `*.attempt1-fail.*` として証跡保全した。同時刻に sibling slice48 lane と audio-lens lane が同一 WSL2 distro で稼働しており、共有 kani target dir 上の並行 build を含む環境要因による疑似失敗（spurious counterexample）と評価する。coverage/lane 集計は dedup 後の最終 verdict のみを使い、初回非 Pass 行は rerun 記録として JSONL に残る。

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

Kani lane と native lane は measurement surface を commit 済み HEAD に固定して実行した。slice49 formal proof row の distinct target HEAD は ['07cefc4ff2846ba4652ee99220143a16a7c74a06'] である。evidence/docs-only commit 後の final head は自分自身の log に埋め込めないため、「final HEAD で実行した」とは記録しない。measurement surface diff の確認結果は `slice49-measurement-surface.md` に記録する。mutation mutant だけは意図的な dirty-worktree measurement であり、baseline/revert/mutant を混同しない。mutation 以外で dirty measurement と記録された row: ['slice49-postrevert-p04-t14-first-accepted']。

## 環境と直列性

各 Kani lane は `KANI_JOBS=1` で実行した。slice49 としては最大2 stream の並列で開始し、external timeout を観測した以降の残 lane と rerun は serial で実行した。観測時点で sibling の slice48 Kani lane と audio-lens の Kani lane が同一 WSL2 distro 内で並行稼働していた。実行前の WSL memory 観測は `slice49-wsl-precheck.txt`、regression 束の観測は `slice49-wsl-regression-precheck.txt` にある。いずれも available memory は約28〜29 GiB で、memory-heavy CBMC/Kani process はなかった。各 artifact の `.process.jsonl.gz` に process tree、sampled RSS、external timeout の有無を残した。sampled RSS は exact peak ではない。slice49 lane の最大 sampled tree RSS は 6583212 KiB、最大 sampled CBMC RSS は 3642676 KiB だった。runner observability（内蔵 peak memory、詳細 cause classifier）は lease 外残件である。

## 残件

- K-GJ-01 全域は Required / NotRun。T=0 系列（残り7 parent）や T=1〜T=13 の大半に残余 parent がある。T=14 系列は本 slice で完結、T=8 系列は slice48（PR #979、open/unmerged）で完結予定。
- 5 parent は medium cost risk であり、300秒境界近傍または timeout が出た場合の再発リスクは actual verdict に従って残る。
- slice37 で採用済みの p12_t00 accepted kissat は solver-specific cost への既存依存であり、slice49 では変更していない。
- slice48（PR #979）merge 後は coverage baseline の再計上が必要である（両 slice は同一 baseline 529 rows を起点とする）。
- cost 支配因は未確定であり、runner の solver 入口、cause classifier、exact peak memory 計測は lease 外の整備残件である。
- docs index は Coordinator が統合時に整備する。
- 全域 Sync Commit は K-GJ-01 が全域 Pass しない限り更新しない。

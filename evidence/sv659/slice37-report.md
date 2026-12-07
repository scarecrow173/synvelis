# slice37 report — K-GJ-01 accepted-outcome solver-cost boundary

生成時刻: 2026-12-07T02:10:45.326485Z

## 対象と採用対策

対象は `trailing::outcomes::p12_t00::first_accepted`（parent `trailing::p12::t00`、n=32、P=12、T=0）だけである。finer split、入力領域削減、assume 追加、oracle 弱化、production seam 変更、wire 検査順変更、unwind 変更は行わない。採用した恒久変更は、対象 child に限る `#[kani::solver(kissat)]` と、その属性を accepted child だけへ適用する macro 経路である。exact harness ID と coverage 単位は変わらない。

## verdict 要約

- target canonical: `Pass`、solver `kissat`、Verification Time `255.68484s`、receipt `slice37-adopted2-p12-t00-first-accepted`。
- coverage accounting: 511 rows・192 Pass / 319 Required-or-NotRun / 0 Fail（actual verdict 照合: 一致）。
- mutation: killed（native detected=yes, Kani detected=yes, byte_equal=yes, post native exit=0, post Kani=passed）。
- production `journal.rs` 恒久 diff: なし。mutation 用の一時 diff は byte-exact revert を確認する。

## Kani lane

| lane | receipt | verdict | solver | Verification Time | cause |
| --- | --- | --- | --- | ---: | --- |
| solo CaDiCaL target | `slice37-solo-p12-t00-first-accepted` | Pass | cadical | 141.20044s | - |
| p11 accepted control | `slice37-control-p11-t00-first-accepted` | Pass | cadical | 251.43196s | - |
| kissat probe 1 | `slice37-kissat-p12-t00-first-accepted` | Pass | kissat | 79.10472s | - |
| kissat probe 2 | `slice37-kissat-repeat-p12-t00-first-accepted` | Pass | kissat | 86.829025s | - |
| adopted target canonical | `slice37-adopted2-p12-t00-first-accepted` | Pass | kissat | 255.68484s | - |
| len00-09 grouped regression | `slice37-exact-len00-09` | NotRun | cadical | 0.637947s | filter resolved to 10 harnesses; not a canonical single-harness Pass |
| len10-19 grouped regression | `slice37-exact-len10-19` | NotRun | cadical | 32.46842s | filter resolved to 10 harnesses; not a canonical single-harness Pass |
| len00 single regression | `slice37-exact-len00-single` | Pass | cadical | 0.53044s | - |
| len01 single regression | `slice37-exact-len01-single` | Pass | cadical | 0.422826s | - |
| bad header regression | `slice37-bad-header` | Pass | cadical | 11.641433s | - |
| incomplete first regression | `slice37-incomplete-first` | Pass | cadical | 11.921042s | - |
| K-GJ-02 regression | `slice37-kgj02` | Pass | cadical | 33.906155s | - |
| K-GJ-03 regression | `slice37-kgj03` | Pass | cadical | 25.981974s | - |
| class outcome regression | `slice37-class-p00-bad-checksum` | Pass | cadical | 26.503283s | - |
| p11 accepted regression | `slice37-regression-p11-t00-first-accepted` | Pass | cadical | 80.701385s | - |
| p05 accepted regression | `slice37-regression-p05-t08-first-accepted` | Pass | cadical | 62.506294s | - |
| p08 accepted regression | `slice37-regression-p08-t14-first-accepted` | Pass | cadical | 78.903206s | - |
| p12 accepted regression | `slice37-regression-p12-t00-first-accepted` | Pass | kissat | 73.90389s | - |
| p12 bad checksum regression | `slice37-regression-p12-t00-first-bad-checksum` | Pass | cadical | 34.90958s | - |
| p12 sequence gap regression | `slice37-regression-p12-t00-first-sequence-gap` | Pass | cadical | 35.023426s | - |

pass 判定は exit 0、runner verdict pass、harnesses_matched=1、failed checks 0、raw log の `VERIFICATION:- SUCCESSFUL`、Verification Time 300秒以内を満たす場合だけである。`slice37-adopted-p12-t00-first-accepted` は macro 実装誤りによる compile failure の iteration evidence であり、coverage には計上しない。

## cost isolation

`slice37-cost-isolation.md` を正本とする。default CaDiCaL solo rerun は 141.20044 秒で Pass し、slice36 の 300 秒 external CBMC timeout は再現しなかった。p11 control は 251.43196 秒だったが、最終 regression では 80.701385 秒で、同じ harness/solver でも実行ごとの差が大きい。入力長だけでは cost 順序を説明できない。GOTO pretty-name map は p11/p12 とも 7,208 entries で、構造的差は固定長 array monomorphization に対応する `Kj20`/`Kj1f` だけだった。CRC/seq constraint、production record allocation/copy、payload equality、prefix re-replay、record-by-record comparison のどれが支配因かは未確定である。

kissat direct probe は auxiliary として 79.10472/86.829025 秒で2回 Pass した。attribute 採用後の最初の canonical lane は 255.68484 秒だったが、最終 regression では 73.90389 秒で再 Pass し、probe と同程度の cost も canonical lane で再現した。`slice37-solver-attribute-metadata.json` は採用後 harness metadata の solver=`Kissat`・unwind=48 を示し、attribute 未到達ではない。canonical 2回の差が大きいため安定した高速化保証ではないが、kissat は proof weakening ではない。solver-specific cost への依存と再発リスクを残件として扱う。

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

`mise run fmt-check` の os error 206 は InfrastructureFailure であり proof/product failure ではない。package-scoped `mise exec -- cargo fmt -p synvelis-gateway -- --check` は補助証拠（canonical = mise）である。

## mutation / proof integrity

mutation id は `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE37`。accepted record payload copy を empty slice へ変え、native oracle と target Kani shard で検出を確認する。verdict、hash、diff artifact、post-revert rerun は `mutation-runs.jsonl`・`slice37-payload-copy-mutation.diff`・`slice37-mutation-native.log.gz`・対象 Kani artifact を正本とする。

## 環境と直列性

すべての Kani lane は `KANI_JOBS=1`・直列である。各 artifact の `.process.jsonl.gz` に process tree、sampled RSS、external timeout の有無を残した。sampled RSS は exact peak ではない。regression driver log には script 編集中の shell read race による operator error が残るが、該当行を verification evidence に使わず、必要な filter は個別 artifact で完走または再実行した。runner observability（内蔵 peak memory、詳細 cause classifier）は lease 外残件である。

## 残件

- kissat canonical lane は 255.68484 秒と 73.90389 秒で run 間変動が大きい。final regression では probe と同程度まで下がったが、cost 再発リスクがある。
- cost 支配因は未確定であり、成分別の staged isolation は今回の conditional branch では実施しなかった。
- T=0・T=8・T=14 系列および K-GJ-01 全域は未完了。全域 Sync Commit は更新しない。
- docs index は Coordinator が統合時に整備する。
- runner の solver 入口、cause classifier、exact peak memory 計測は lease 外の整備残件である。

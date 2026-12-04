# Slice 28 gateway replay short-tail parent generalization

K-GJ-01 全域は **Required / NotRun** のままである。この slice は `trailing::p04::t00`（n=24）、`trailing::p09::t08`（n=37）、`trailing::p06::t15`（n=41）を、既存の short-tail outcome helper でそれぞれ3件の child shard へ分解した。親行と子行は二重計上しない。全域 Sync Commit は更新しない。

## 分解と coverage

各 parent は、完全な先頭フレームについて格納 checksum `S`、独立 CRC `C`、wire seq `s` を `S != C`、`S = C ∧ s != 0`、`S = C ∧ s = 0` に分解した。3領域は排他的かつ網羅的である。CRC 不一致は任意の非零差分 `d` で `S = C xor d` と構成し、payload と残り byte は任意である。`T < 16` では受理後に第2ヘッダーへ到達せず、`T=0` では `CleanEnd`、`T>0` では `TornTail` で停止する。

[target audit](slice28-target-audit.json) は3件が slice 27 後の coverage 上 Required / NotRun で、既存 child filter と重複しないことを確認した。[matrix](slice28-matrix.tsv) と [coverage audit](slice28-coverage-audit.json) は、slice 27 の457行から親3行を外した454行へ子9行を加えた463行、120 Pass・343 Required / NotRunを確認した。production seam、wire 検査順、oracle、unwinding assertion は変更していない。

## 実行環境と判定

正規入口は Windows x64 から WSL2 Ubuntu x86_64 の `KANI_PACKAGE=synvelis-gateway KANI_JOBS=1 KANI_HARNESS=<filter> mise run test-formal-kani`。Kani 0.68.0、CBMC 6.11.0、各 CBMC process の外側予算は300秒である。Pass は failed checks 0、`VERIFICATION:- SUCCESSFUL`、Kani Verification Time が300秒以内のものだけである。wall は compile/loading を含む。RSS は約1秒間隔の process tree sample であり正確な peak ではない。

3 parent lane と回帰 lane は並列実行した。wall や VT の小さな差から性能因果を主張しない。parent proof の target SHA は `59e01d01a5953280bbb31578510972cc2afc7cf2`、回帰の target SHA は `0a698b08c8d3b9a431295eccb1fe5b6016d1cfa0` である。これらの target 間で `journal.rs`、formal harness、outcome harness、trailing harness の SHA256 は同一であり、差分は evidence script と証跡だけである。最終確認前に `origin/main` `b1ef2069c3ab73ff061fe52ca022fa779d0700b6` を merge commit `f7d7d37b1cd78bf6723230151096e1673fa4efac` で取り込んだ。取込み差分は app/player とその証跡であり、gateway の source/harness hash は変わらなかった。

## 新規 child shard の実測

| 対象 | verdict / exit | 成功数 | VT 最大 (秒) | VT 合計 (秒) | wall (秒) |
| --- | --- | ---: | ---: | ---: | ---: |
| [P04/T00 outcomes](slice28-p04-t00.log.gz) | Pass / 0 | 3 / 3 | 102.053 | 159.890 | 288.713 |
| [P09/T08 outcomes](slice28-p09-t08.log.gz) | Pass / 0 | 3 / 3 | 95.323 | 164.840 | 293.249 |
| [P06/T15 outcomes](slice28-p06-t15.log.gz) | Pass / 0 | 3 / 3 | 79.557 | 146.391 | 273.603 |

個別 VT の最大は 102.053秒、9件合計は 471.121秒で、全9件が300秒以内に Pass した。timeout、unwinding failure、OOM、内部停滞は観測しなかった。parent lane の RSS sample 最大は tree 3,635,232 KiB、CBMC 2,060,352 KiBだった。並列実行のため、絶対値は環境負荷を含む。

## Cost driver の分解

- 受理枝: 3 parent とも accepted が79.557〜102.053秒で、拒否枝より大きい。payload copy、Vec equality、非空 prefix 再 replay が主要な cost である。
- 拒否枝: bad checksum と sequence gap は同じ parent 内で近い。P04/T00 は28.385/29.453秒、P09/T08 は34.093/35.424秒、P06/T15 は32.689/34.145秒だった。sequence 条件単独の大きな増分は観測されない。
- 入力幅: n=24/37/41 の3点では accepted が単調に増えない。この3点だけでは入力幅と cost の性能因果を主張しない。
- unwind: すべて unwind64 固定であり controlled variation ではない。unwinding failure はなく、各 shard は Pass である。

## Kani 回帰

| 対象 | verdict / exit | 成功数 | VT 最大 (秒) | wall (秒) |
| --- | --- | ---: | ---: | ---: |
| [len00〜09](slice28-exact-len00-09.log.gz) | Pass / 0 | 10 / 10 | 3.500 | 390.052 |
| [len10〜19](slice28-exact-len10-19.log.gz) | Pass / 0 | 10 / 10 | 125.433 | 659.227 |
| [先頭ヘッダー拒否](slice28-bad-header.log.gz) | Pass / 0 | 1 / 1 | 33.407 | 334.873 |
| [先頭フレーム不足](slice28-incomplete-first.log.gz) | Pass / 0 | 1 / 1 | 52.603 | 232.408 |
| [K-GJ-02](slice28-kgj02.log.gz) | Pass / 0 | 1 / 1 | 187.230 | 440.539 |
| [K-GJ-03](slice28-kgj03.log.gz) | Pass / 0 | 1 / 1 | 28.311 | 81.308 |
| [class payload00 bad_checksum](slice28-class-p00-bad-checksum.log.gz) | Pass / 0 | 1 / 1 | 91.285 | 401.180 |
| [slice 20 代表](slice28-slice20-representative.log.gz) | Pass / 0 | 1 / 1 | 110.393 | 423.076 |
| [slice 21 代表](slice28-slice21-representative.log.gz) | Pass / 0 | 1 / 1 | 203.286 | 499.842 |
| [slice 22 代表](slice28-slice22-representative.log.gz) | Pass / 0 | 1 / 1 | 87.738 | 217.974 |
| [slice 23 代表](slice28-slice23-representative.log.gz) | Pass / 0 | 1 / 1 | 29.039 | 80.123 |
| [slice 24 代表](slice28-slice24-representative.log.gz) | Pass / 0 | 1 / 1 | 23.207 | 70.987 |
| [slice 25 代表](slice28-slice25-representative.log.gz) | Pass / 0 | 1 / 1 | 49.561 | 100.694 |
| [slice 26 代表](slice28-slice26-representative.log.gz) | Pass / 0 | 1 / 1 | 132.244 | 191.463 |
| [slice 27 代表](slice28-slice27-representative.log.gz) | Pass / 0 | 1 / 1 | 76.567 | 131.021 |

回帰は全て Pass / exit 0 だった。wall は初期の並列 compile lock と lane 間の CPU 競合を含む。回帰 VT も並列負荷下で slice 27 より大きいものがあるが、全て300秒以内であり、性能因果は主張しない。各 invocation の対象 SHA、source hash、VT、RSS は [proof ledger](formal-proof-runs.jsonl) に記録する。回帰 lane の RSS sample 最大は slice 26 代表の tree 6,444,008 KiB、CBMC 3,690,592 KiBだったが OOM にはならなかった。

## Windows OS-L1

| コマンド | exit | 結果 |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | NotRun。Windows OS error 206 |
| `mise exec -- cargo fmt -p synvelis-gateway -- --check` | 0 | Pass。package 補助証拠 |
| `mise run check synvelis-gateway` | 0 | Pass |
| `mise run lint synvelis-gateway` | 0 | Pass |
| `mise run test synvelis-gateway` | 0 | Pass |
| `mise run test-formal` | 0 | Pass。gateway 63件、recording 16件 |
| `mise exec -- prek run --all-files` | 0 | Pass |

[Windows 実走ログ](slice28-native.log.gz)、main 取込み後の[最終確認](slice28-postmerge-final.log.gz)、[prek 実走ログ](slice28-prek.txt) を参照する。GUI-L2 と EXT-L3 は NotApplicable。ローカル検証は変更範囲の証拠であり、統合検証は merge 後の対象 SHA の CI 証拠で判定する。

## Mutation と復元

CRC より seq を先に検査する first-outcome 優先順位変異を使った。[変異差分](slice28-crc-priority-mutation.diff)。

| lane | 変異時 | 復元後 |
| --- | --- | --- |
| Windows `mise run test-formal` | Fail / exit 101。`payload00_classification_and_nonempty_prefix` が SequenceGap を返し、期待 BadChecksum と不一致 | Pass / exit 0。gateway 63件、recording 16件 |
| WSL2 `trailing::outcomes::p04_t00::first_bad_checksum` | Fail / exit 1、VT 27.287秒、wall 80.821秒 | Pass / exit 0、VT 28.414秒、wall 74.072秒 |

baseline/復元後の `journal.rs` SHA256 は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC`、変異時は `CD0149C9F0BAB72A36790F1A88C42F547889AE2B7CE16EE63C69A1E8A49CBEDA` だった。復元後 `git diff --quiet` は exit 0 で、source hash は byte-for-byte に一致した。[native 実走](slice28-mutation-native.log.gz)、[Kani 変異時](slice28-mutant-p04-first-crc.log.gz)、[Kani 復元後](slice28-postrevert-p04-first-crc.log.gz) を参照する。mutation ledger の verdict は `killed` である。mutation は merge 前の evidence-only commit `da26f9262e8f53692f736029b0051bd1fdd5007a` で実行したが、その後の merge でも対象 source hash は同一である。

## 残件

全域 K-GJ-01 は Required / NotRun であり、`scarecrow173/synvelis#659` は close しない。44 byte超、cap 近傍の有効 payload、allocation failure、file/FS/recovery、Authorization、製品全体はこの保証に含めない。docs index は Coordinator が統合時に整備する。

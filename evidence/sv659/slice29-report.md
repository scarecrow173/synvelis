# Slice 29 gateway replay short-tail parent generalization

K-GJ-01 全域は **Required / NotRun** のままである。この slice は `trailing::p05::t00`（n=25）、`trailing::p10::t08`（n=38）、`trailing::p05::t15`（n=40）を、既存の short-tail outcome helper でそれぞれ3件の child shard へ分解した。親行と子行は二重計上しない。全域 Sync Commit は更新しない。

## 分解と coverage

各 parent は、完全な先頭フレームについて格納 checksum `S`、独立 CRC `C`、wire seq `s` を `S != C`、`S = C ∧ s != 0`、`S = C ∧ s = 0` に分解した。3領域は排他的かつ網羅的である。CRC 不一致は任意の非零差分 `d` で `S = C xor d` と構成し、payload と残り byte は任意である。`T < 16` では受理後に第2ヘッダーへ到達せず、`T=0` では `CleanEnd`、`T>0` では `TornTail` で停止する。

[target audit](slice29-target-audit.json) は3件が slice 28 後の coverage 上 Required / NotRun で、trailing parent に存在し、変更前の outcomes macro 一覧と既存 child filter に重複がないことを確認した。[matrix](slice29-matrix.tsv) と [coverage audit](slice29-coverage-audit.json) は、slice 28 の463行から親3行を外した460行へ子9行を加えた469行、129 Pass・340 Required / NotRunを確認した。production seam、wire 検査順、oracle、unwinding assertion は変更していない。

## 実行環境と判定

正規入口は Windows x64 から WSL2 Ubuntu x86_64 の `KANI_PACKAGE=synvelis-gateway KANI_JOBS=1 KANI_HARNESS=<filter> mise run test-formal-kani`。Kani 0.68.0、CBMC 6.11.0、各 CBMC process の外側予算は300秒である。Pass は failed checks 0、`VERIFICATION:- SUCCESSFUL`、Kani Verification Time が300秒以内のものだけである。wall は compile/loading を含む。RSS は約1秒間隔の process tree sample であり正確な peak ではない。

3 parent lane と回帰 lane は並列実行した。wall や VT の小さな差から性能因果を主張しない。parent proof、回帰、mutation の target SHA はいずれも `ff9f1939a4a3cd4c52ee6ce176091693e0c2907f` である。最終確認前に `origin/main` `02a211ea2ecc5d0a0ef3ffeac2bc02e69b59cbcd` を merge commit `1967cefd28b05cc3702595ad44fd9799412f74c4` で取り込んだ。取込み差分は app/vcs-write の検証証跡であり、`journal.rs`、formal harness、outcome harness、trailing harness の SHA256 は変わらない。

## 新規 child shard の実測

| 対象 | verdict / exit | 成功数 | VT 最大 (秒) | VT 合計 (秒) | wall (秒) |
| --- | --- | ---: | ---: | ---: | ---: |
| [P05/T00 outcomes](slice29-p05-t00.log.gz) | Pass / 0 | 3 / 3 | 85.517 | 148.054 | 313.597 |
| [P10/T08 outcomes](slice29-p10-t08.log.gz) | Pass / 0 | 3 / 3 | 100.598 | 169.465 | 337.191 |
| [P05/T15 outcomes](slice29-p05-t15.log.gz) | Pass / 0 | 3 / 3 | 86.653 | 147.475 | 311.987 |

個別 VT の最大は 100.598秒、9件合計は 464.993秒で、全9件が300秒以内に Pass した。timeout、unwinding failure、OOM、内部停滞は観測しなかった。parent lane の RSS sample 最大は tree 3,678,676 KiB、CBMC 2,186,212 KiBだった。並列実行のため、絶対値は環境負荷を含む。

## Cost driver の分解

- 受理枝: 3 parent とも accepted が85.517〜100.598秒で、拒否枝より大きい。payload copy、Vec equality、非空 prefix 再 replay が主要な cost である。
- 拒否枝: bad checksum と sequence gap は同じ parent 内で近い。P05/T00 は32.083/30.453秒、P10/T08 は32.366/36.501秒、P05/T15 は30.556/30.266秒だった。sequence 条件単独の大きな増分は観測されない。
- 入力幅: n=25/38/40 の3点では accepted が単調に増えない。この3点だけでは入力幅と cost の性能因果を主張しない。
- unwind: 新規 trailing outcome shard は unwind48 固定であり controlled variation ではない。unwinding failure はなく、各 shard は Pass である。

## Kani 回帰

| 対象 | verdict / exit | 成功数 | VT 最大 (秒) | wall (秒) |
| --- | --- | ---: | ---: | ---: |
| [len00〜09](slice29-exact-len00-09.log.gz) | Pass / 0 | 10 / 10 | 0.718 | 140.595 |
| [len10〜19](slice29-exact-len10-19.log.gz) | Pass / 0 | 10 / 10 | 30.853 | 220.600 |
| [先頭ヘッダー拒否](slice29-bad-header.log.gz) | Pass / 0 | 1 / 1 | 12.338 | 127.524 |
| [先頭フレーム不足](slice29-incomplete-first.log.gz) | Pass / 0 | 1 / 1 | 12.403 | 86.897 |
| [K-GJ-02](slice29-kgj02.log.gz) | Pass / 0 | 1 / 1 | 45.664 | 105.774 |
| [K-GJ-03](slice29-kgj03.log.gz) | Pass / 0 | 1 / 1 | 26.130 | 79.221 |
| [class payload00 bad_checksum](slice29-class-p00-bad-checksum.log.gz) | Pass / 0 | 1 / 1 | 30.687 | 148.541 |
| [slice 20 代表](slice29-slice20-representative.log.gz) | Pass / 0 | 1 / 1 | 55.645 | 177.319 |
| [slice 21 代表](slice29-slice21-representative.log.gz) | Pass / 0 | 1 / 1 | 50.533 | 115.875 |
| [slice 22 代表](slice29-slice22-representative.log.gz) | Pass / 0 | 1 / 1 | 80.125 | 151.107 |
| [slice 23 代表](slice29-slice23-representative.log.gz) | Pass / 0 | 1 / 1 | 26.318 | 75.197 |
| [slice 24 代表](slice29-slice24-representative.log.gz) | Pass / 0 | 1 / 1 | 24.309 | 77.650 |
| [slice 25 代表](slice29-slice25-representative.log.gz) | Pass / 0 | 1 / 1 | 49.988 | 101.424 |
| [slice 26 代表](slice29-slice26-representative.log.gz) | Pass / 0 | 1 / 1 | 157.142 | 226.369 |
| [slice 27 代表](slice29-slice27-representative.log.gz) | Pass / 0 | 1 / 1 | 71.842 | 129.915 |
| [slice 28 代表](slice29-slice28-representative.log.gz) | Pass / 0 | 1 / 1 | 25.355 | 74.095 |

回帰は全て Pass / exit 0 だった。wall は初期の並列 compile lock と lane 間の CPU 競合を含む。回帰 VT も並列負荷下で変動するが、全て300秒以内であり、性能因果は主張しない。各 invocation の対象 SHA、source hash、VT、RSS は [proof ledger](formal-proof-runs.jsonl) に記録する。回帰 lane の RSS sample 最大は slice 26 代表の tree 6,625,344 KiB、CBMC 3,725,452 KiBだったが OOM にはならなかった。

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

[Windows 実走ログ](slice29-native.log.gz)、main 確認後の[最終確認](slice29-postmerge-final.log.gz)、[prek 実走ログ](slice29-prek.txt) を参照する。GUI-L2 と EXT-L3 は NotApplicable。ローカル検証は変更範囲の証拠であり、統合検証は merge 後の対象 SHA の CI 証拠で判定する。

## Mutation と復元

CRC より seq を先に検査する first-outcome 優先順位変異を使った。[変異差分](slice29-crc-priority-mutation.diff)。

| lane | 変異時 | 復元後 |
| --- | --- | --- |
| Windows `mise run test-formal` | Fail / exit 101。`payload00_classification_and_nonempty_prefix` が SequenceGap を返し、期待 BadChecksum と不一致 | Pass / exit 0。gateway 63件、recording 16件 |
| WSL2 `trailing::outcomes::p05_t00::first_bad_checksum` | Fail / exit 1、VT 25.697秒、wall 80.718秒 | Pass / exit 0、VT 27.507秒、wall 73.098秒 |

baseline/復元後の `journal.rs` SHA256 は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC`、変異時は `CD0149C9F0BAB72A36790F1A88C42F547889AE2B7CE16EE63C69A1E8A49CBEDA` だった。復元後 `git diff --quiet` は exit 0 で、source hash は byte-for-byte に一致した。[native 実走](slice29-mutation-native.log.gz)、[Kani 変異時](slice29-mutant-p05-first-crc.log.gz)、[Kani 復元後](slice29-postrevert-p05-first-crc.log.gz) を参照する。mutation ledger の verdict は `killed` である。

## 残件

全域 K-GJ-01 は Required / NotRun であり、`scarecrow173/synvelis#659` は close しない。44 byte超、cap 近傍の有効 payload、allocation failure、file/FS/recovery、Authorization、製品全体はこの保証に含めない。docs index は Coordinator が統合時に整備する。

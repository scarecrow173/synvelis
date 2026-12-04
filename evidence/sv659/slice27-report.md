# Slice 27 gateway replay short-tail parent generalization

K-GJ-01 全域は **Required / NotRun** のままである。この slice は `trailing::p03::t00`（n=23）、`trailing::p08::t08`（n=36）、`trailing::p07::t15`（n=42）を、既存の short-tail outcome helper でそれぞれ3件の child shard へ分解した。親行と子行は二重計上しない。全域 Sync Commit は更新しない。

## 分解と coverage

各 parent は、完全な先頭フレームについて格納 checksum `S`、独立 CRC `C`、wire seq `s` を `S != C`、`S = C ∧ s != 0`、`S = C ∧ s = 0` に分解した。3領域は排他的かつ網羅的である。CRC 不一致は任意の非零差分 `d` で `S = C xor d` と構成し、payload と残り byte は任意である。`T < 16` では受理後に第2ヘッダーへ到達せず、`T=0` では `CleanEnd`、`T>0` では `TornTail` で停止する。

[target audit](slice27-target-audit.json) は3件が slice 25 後の coverage 上 Required / NotRun で、既存 child filter と重複しないことを確認した。[matrix](slice27-matrix.tsv) と [coverage audit](slice27-coverage-audit.json) は、slice 25 の451行から親3行を外した448行へ子9行を加えた457行、111 Pass・346 Required / NotRunを確認した。production seam、wire 検査順、oracle、unwinding assertion は変更していない。

## 実行環境と判定

正規入口は Windows x64 から WSL2 Ubuntu x86_64 の `KANI_PACKAGE=synvelis-gateway KANI_JOBS=1 KANI_HARNESS=<filter> mise run test-formal-kani`。Kani 0.68.0、CBMC 6.11.0、各 CBMC process の外側予算は300秒である。Pass は failed checks 0、`VERIFICATION:- SUCCESSFUL`、Kani Verification Time が300秒以内のものだけである。wall は compile/loading を含む。RSS は約1秒間隔の process tree sample であり正確な peak ではない。

3 parent lane は並列実行した。wall や VT の小さな差から性能因果を主張しない。parent proof の target SHA は `015a64ff5ae86430c4471dab7b1566747b53b40a`、回帰の target SHA は `d2dcdbdfda972d695cec1c040d566db27d55e27f` と `765b7be20c78a930fbf3666501d6423ed18b8ac4` である。これらの target 間で `journal.rs`、formal harness、outcome harness、trailing harness の SHA256 は同一であり、差分は evidence script と証跡だけである。その後の merge `6f72c5eb2050bc2c80487b6c6582e9a6c8e89de0` は origin/main `69513284` を取り込んだが、変更は gateway の source/harness に及ばず、これらの hash を変えない。

## 新規 child shard の実測

| 対象 | verdict / exit | 成功数 | VT 最大 (秒) | VT 合計 (秒) | wall (秒) |
| --- | --- | ---: | ---: | ---: | ---: |
| [P03/T00 outcomes](slice27-p03-t00.log.gz) | Pass / 0 | 3 / 3 | 94.079 | 160.727 | 289.554 |
| [P08/T08 outcomes](slice27-p08-t08.log.gz) | Pass / 0 | 3 / 3 | 94.364 | 171.959 | 302.937 |
| [P07/T15 outcomes](slice27-p07-t15.log.gz) | Pass / 0 | 3 / 3 | 88.196 | 164.807 | 292.428 |

個別 VT の最大は 94.364秒、9件合計は 497.494秒で、全9件が300秒以内に Pass した。timeout、unwinding failure、OOM、内部停滞は観測しなかった。parent lane の RSS sample 最大は tree 3,597,948 KiB、CBMC 2,002,508 KiBだった。並列実行のため、絶対値は環境負荷を含む。

## Cost driver の分解

- 受理枝: 3 parent とも accepted が88〜95秒で、拒否枝より大きい。payload copy、Vec equality、非空 prefix 再 replay が主要な cost である。
- 拒否枝: bad checksum と sequence gap は同じ parent 内で近い。sequence 条件単独の大きな増分は観測されない。
- 入力幅: n=23/36/42 で拒否枝は31〜43秒だった。入力幅の増加に伴う傾向はあるが、accepted は88〜95秒に収まっており、この3点だけでは単調な性能因果を主張しない。
- unwind: すべて unwind64 固定であり controlled variation ではない。unwinding failure はなく、各 shard は Pass である。

## Kani 回帰

| 対象 | verdict / exit | 成功数 | VT 最大 (秒) | wall (秒) |
| --- | --- | ---: | ---: | ---: |
| [len00〜09](slice27-exact-len00-09.log.gz) | Pass / 0 | 10 / 10 | 3.330 | 176.290 |
| [len10〜19](slice27-exact-len10-19.log.gz) | Pass / 0 | 10 / 10 | 29.276 | 218.174 |
| [先頭ヘッダー拒否](slice27-bad-header.log.gz) | Pass / 0 | 1 / 1 | 30.687 | 145.063 |
| [先頭フレーム不足](slice27-incomplete-first.log.gz) | Pass / 0 | 1 / 1 | 12.682 | 110.213 |
| [K-GJ-02](slice27-kgj02.log.gz) | Pass / 0 | 1 / 1 | 43.086 | 95.754 |
| [K-GJ-03](slice27-kgj03.log.gz) | Pass / 0 | 1 / 1 | 26.460 | 79.028 |
| [class payload00 bad_checksum](slice27-class-p00-bad-checksum.log.gz) | Pass / 0 | 1 / 1 | 65.515 | 182.941 |
| [slice 20 代表](slice27-slice20-representative.log.gz) | Pass / 0 | 1 / 1 | 89.391 | 209.172 |
| [slice 21 代表](slice27-slice21-representative.log.gz) | Pass / 0 | 1 / 1 | 51.102 | 120.997 |
| [slice 22 代表](slice27-slice22-representative.log.gz) | Pass / 0 | 1 / 1 | 79.318 | 144.785 |
| [slice 23 代表](slice27-slice23-representative.log.gz) | Pass / 0 | 1 / 1 | 28.223 | 76.455 |
| [slice 24 代表](slice27-slice24-representative.log.gz) | Pass / 0 | 1 / 1 | 23.705 | 122.264 |
| [slice 25 代表](slice27-slice25-representative.log.gz) | Pass / 0 | 1 / 1 | 49.475 | 100.316 |

回帰は全て Pass / exit 0 だった。wall は初期の並列 compile lock を含む。各 invocation の対象 SHA、source hash、VT、RSS は [proof ledger](formal-proof-runs.jsonl) に記録する。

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

[Windows 実走ログ](slice27-native.log.gz)、main 取込み後の[最終確認](slice27-postmerge-final.log.gz)、[prek 実走ログ](slice27-prek.txt) を参照する。GUI-L2 と EXT-L3 は NotApplicable。ローカル検証は変更範囲の証拠であり、統合検証は merge 後の対象 SHA の CI 証拠で判定する。

## Mutation と復元

CRC より seq を先に検査する first-outcome 優先順位変異を使った。[変異差分](slice27-crc-priority-mutation.diff)。

| lane | 変異時 | 復元後 |
| --- | --- | --- |
| Windows `mise run test-formal` | Fail / exit 101。`payload00_classification_and_nonempty_prefix` が SequenceGap を返し、期待 BadChecksum と不一致 | Pass / exit 0。gateway 63件、recording 16件 |
| WSL2 `trailing::outcomes::p03_t00::first_bad_checksum` | Fail / exit 1、VT 24.381秒、wall 76.425秒 | Pass / exit 0、VT 26.670秒、wall 71.669秒 |

baseline/復元後の `journal.rs` SHA256 は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC`、変異時は `CD0149C9F0BAB72A36790F1A88C42F547889AE2B7CE16EE63C69A1E8A49CBEDA` だった。復元後 `git diff --quiet` は exit 0 で、source hash は byte-for-byte に一致した。[native 実走](slice27-mutation-native.log.gz)、[Kani 変異時](slice27-mutant-p03-first-crc.log.gz)、[Kani 復元後](slice27-postrevert-p03-first-crc.log.gz) を参照する。mutation ledger の verdict は `killed` である。

## 残件

全域 K-GJ-01 は Required / NotRun であり、`scarecrow173/synvelis#659` は close しない。44 byte超、cap 近傍の有効 payload、allocation failure、file/FS/recovery、Authorization、製品全体はこの保証に含めない。docs index は Coordinator が統合時に整備する。

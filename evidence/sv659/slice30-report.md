# Slice 30 gateway replay short-tail parent generalization

K-GJ-01 全域は **Required / NotRun** のままである。この slice は `trailing::p06::t00`（n=26）、`trailing::p11::t08`（n=39）、`trailing::p04::t15`（n=39）を、既存の short-tail outcome helper でそれぞれ3件の child shard へ分解した。親行と子行は二重計上しない。全域 Sync Commit は更新しない。

## 分解と coverage

各 parent は、完全な先頭フレームについて格納 checksum `S`、独立 CRC `C`、wire seq `s` を `S != C`、`S = C ∧ s != 0`、`S = C ∧ s = 0` に分解した。3領域は排他的かつ網羅的である。CRC 不一致は任意の非零差分 `d` で `S = C xor d` と構成し、payload と残り byte は任意である。`T < 16` では受理後に第2ヘッダーへ到達せず、`T=0` では `CleanEnd`、`T>0` では `TornTail` で停止する。

[target audit](slice30-target-audit.json) は3件が slice 29 後の coverage 上 Required / NotRun で、trailing parent に存在し、変更前の outcomes macro 一覧と既存 child filter に重複がないことを確認した。[matrix](slice30-matrix.tsv) と [coverage audit](slice30-coverage-audit.json) は、slice 29 の469行から親3行を外した466行へ子9行を加えた475行、138 Pass・337 Required / NotRunを確認した。production seam、wire 検査順、oracle、unwinding assertion は変更していない。

freeze した exact child shard ID は `trailing::outcomes::p06_t00::{first_bad_checksum,first_sequence_gap,first_accepted}`、`trailing::outcomes::p11_t08::{first_bad_checksum,first_sequence_gap,first_accepted}`、`trailing::outcomes::p04_t15::{first_bad_checksum,first_sequence_gap,first_accepted}` である。

## 実行環境と判定

正規入口は Windows x64 から WSL2 Ubuntu x86_64 の `KANI_PACKAGE=synvelis-gateway KANI_JOBS=1 KANI_HARNESS=<filter> mise run test-formal-kani`。Kani 0.68.0、CBMC 6.11.0、各 CBMC process の外側予算は300秒である。Pass は failed checks 0、`VERIFICATION:- SUCCESSFUL`、Kani Verification Time が300秒以内のものだけである。wall は compile/loading を含む。RSS は約1秒間隔の process tree sample であり正確な peak ではない。

parent lane と回帰 lane は並列実行した。wall や VT の小さな差から性能因果を主張しない。proof ledger の `target_sha` は dispatch base `031cbc46cecb26fe9927901fd656f7ddf4eccbcb` であり、実行時の exact な対象内容は source/harness hash で固定する。`journal.rs` SHA256 は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC`、`trailing.rs` SHA256 は `A357A56DF4D0B6F500161382CF71A5C4D88CB376173AD97B03D7EF881EC47911`、`outcomes.rs` SHA256 は `514CDE77EE3D0DB30E10C6D3BEB6C2AC57DE722D49FD946FE9016CC45D599C65` である。最終確認時点の `origin/main` も `031cbc46cecb26fe9927901fd656f7ddf4eccbcb` で、追加 merge はなかった。

初回の3 parent 並列実行では `p06_t00::first_accepted` と `p11_t08::first_accepted` が外側 CBMC timeout で NotRun となった。これらを Pass とせず、単独再実行で coverage 判定用の complete group を取り直した。初回 NotRun の証跡は [p06初回](slice30-p06-t00.log.gz)・[p11初回](slice30-p11-t08.log.gz) に残る。`p06_t00::first_accepted` の診断 probe は Pass したが complete group ではないため coverage に使わず、[probe](slice30-p06-accepted-probe.log.gz) として残す。

## 新規 child shard の実測

| 対象 | verdict / exit | 成功数 | VT 最大 (秒) | VT 合計 (秒) | wall (秒) |
| --- | --- | ---: | ---: | ---: | ---: |
| [P06/T00 outcomes](slice30-p06-t00-retry.log.gz) | Pass / 0 | 3 / 3 | 78.410 | 139.010 | 187.074 |
| [P11/T08 outcomes](slice30-p11-t08-retry.log.gz) | Pass / 0 | 3 / 3 | 119.756 | 231.620 | 281.931 |
| [P04/T15 outcomes](slice30-p04-t15.log.gz) | Pass / 0 | 3 / 3 | 270.441 | 555.556 | 1019.744 |

個別 VT の最大は 270.441秒、9件合計は926.186秒で、全9件が300秒以内に Pass した。unwinding failure、OOM、zero-match は観測しなかった。parent lane の RSS sample 最大は tree 4,539,152 KiB、CBMC 2,053,740 KiBだった。`P04/T15` は初回の高負荷並列実行側の結果であり、`P06/T00` と `P11/T08` は単独再実行の結果である。この実行条件差があるため、parent 間の VT 差を入力形状だけへ帰因しない。

## Cost driver の分解

- 受理枝: 3 parent とも accepted が最大で、78.410秒・119.756秒・270.441秒だった。payload copy、Vec equality、非空 prefix 再 replay が主要な cost であるという既存仮説と矛盾しない。
- 拒否枝: `P06/T00` は bad checksum 30.541秒、sequence gap 30.059秒で近い。`P11/T08` は47.721秒・64.142秒、`P04/T15` は112.190秒・172.925秒だった。ただし `P04/T15` は高負荷並列実行の値であり、sequence 条件単独の増分とは断定しない。
- 入力幅: n=26/39/39 の3点では accepted が単調に増えない。並列負荷差もあるため、この3点から入力幅と cost の性能因果を主張しない。
- unwind: 新規 trailing outcome shard は unwind48 固定であり controlled variation ではない。unwinding failure はなく、各 shard は Pass である。

## Kani 回帰

| 対象 | verdict / exit | 成功数 | VT 最大 (秒) | wall (秒) |
| --- | --- | ---: | ---: | ---: |
| [len00〜09](slice30-exact-len00-09.log.gz) | Pass / 0 | 10 / 10 | 4.101 | 977.880 |
| [len10〜19](slice30-exact-len10-19.log.gz) | Pass / 0 | 10 / 10 | 162.778 | 1405.312 |
| [先頭ヘッダー拒否](slice30-bad-header.log.gz) | Pass / 0 | 1 / 1 | 42.208 | 942.685 |
| [先頭フレーム不足](slice30-incomplete-first.log.gz) | Pass / 0 | 1 / 1 | 65.190 | 978.544 |
| [K-GJ-02](slice30-kgj02.log.gz) | Pass / 0 | 1 / 1 | 199.434 | 1063.137 |
| [K-GJ-03](slice30-kgj03.log.gz) | Pass / 0 | 1 / 1 | 106.899 | 960.946 |
| [class payload00 bad_checksum](slice30-class-p00-bad-checksum.log.gz) | Pass / 0 | 1 / 1 | 104.830 | 988.402 |
| [slice 20 代表](slice30-slice20-representative.log.gz) | Pass / 0 | 1 / 1 | 100.959 | 533.115 |
| [slice 21 代表](slice30-slice21-representative.log.gz) | Pass / 0 | 1 / 1 | 102.992 | 535.682 |
| [slice 22 代表](slice30-slice22-representative.log.gz) | Pass / 0 | 1 / 1 | 155.886 | 588.001 |
| [slice 23 代表](slice30-slice23-representative.log.gz) | Pass / 0 | 1 / 1 | 77.252 | 509.768 |
| [slice 24 代表](slice30-slice24-representative.log.gz) | Pass / 0 | 1 / 1 | 65.790 | 496.182 |
| [slice 25 代表](slice30-slice25-representative.log.gz) | Pass / 0 | 1 / 1 | 70.389 | 450.503 |
| [slice 26 代表](slice30-slice26-representative.log.gz) | Pass / 0 | 1 / 1 | 162.130 | 543.088 |
| [slice 27 代表](slice30-slice27-representative.log.gz) | Pass / 0 | 1 / 1 | 95.458 | 475.774 |
| [slice 28 代表](slice30-slice28-representative.log.gz) | Pass / 0 | 1 / 1 | 37.340 | 417.046 |
| [slice 29 代表](slice30-slice29-representative.log.gz) | Pass / 0 | 1 / 1 | 40.760 | 418.767 |

回帰は全て Pass / exit 0 だった。wall は並列 lane 間の compile lock と CPU 競合を含み、特に初回の並列 batch では大きい。回帰 VT も並列負荷下で変動するが、全て300秒以内であり、性能因果は主張しない。各 invocation の対象 SHA、source hash、VT、RSS は [proof ledger](formal-proof-runs.jsonl) に記録する。回帰 lane の RSS sample 最大は slice 26 代表の tree 6,718,484 KiB、CBMC 3,690,248 KiBだったが OOM にはならなかった。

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

[Windows 実走ログ](slice30-native.log.gz) と [prek 実走ログ](slice30-prek.txt) を参照する。GUI-L2 と EXT-L3 は NotApplicable。ローカル検証は変更範囲の証拠であり、統合検証は merge 後の対象 SHA の CI 証拠で判定する。

## Mutation と復元

CRC より seq を先に検査する first-outcome 優先順位変異を使った。[変異差分](slice30-crc-priority-mutation.diff)。

| lane | 変異時 | 復元後 |
| --- | --- | --- |
| Windows `mise run test-formal` | Fail / exit 101。`payload00_classification_and_nonempty_prefix` が SequenceGap を返し、期待 BadChecksum と不一致 | Pass / exit 0。gateway 63件、recording 16件 |
| WSL2 `trailing::outcomes::p06_t00::first_bad_checksum` | Fail / exit 1、VT 28.491秒、wall 79.424秒、counterexample | Pass / exit 0、VT 29.806秒、wall 74.575秒 |

baseline/復元後の `journal.rs` SHA256 は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC`、変異時は `CD0149C9F0BAB72A36790F1A88C42F547889AE2B7CE16EE63C69A1E8A49CBEDA` だった。復元後 `git diff --quiet` は exit 0 で、source hash は byte-for-byte に一致した。[native 実走](slice30-mutation-native.log.gz)、[Kani 変異時](slice30-mutant-p06-first-crc.log.gz)、[Kani 復元後](slice30-postrevert-p06-first-crc.log.gz) を参照する。mutation ledger の verdict は `killed` である。

## pstack Verification 分類

- Runtime Verification: Pass。Windows OS-L1 の package/native lane と mutation/revert 後の `mise run test-formal` が実走 Pass した。`mise run fmt-check` だけは Windows OS error 206 の環境制限で NotRun とし、package 限定の rustfmt check を補助証拠にした。
- Formal Verification: Pass（bounded shard に限定）。新規9件、len00〜19、先頭拒否2件、class outcome 代表、K-GJ-02/03、slice 20〜29代表、mutation/revert の selective Kani が実走し、Pass と記録したものは failed checks 0・`VERIFICATION:- SUCCESSFUL`・VT 300秒以内を満たす。全域 K-GJ-01 は Required / NotRun のままである。
- session-subagent: NotRun。quota escalation 回避のユーザー指定に従い、swarm・poteto-agent・interrogate・arena 等の session-subagent は使わず、親セッションで direct に調査・編集・検証した。

## 残件

全域 K-GJ-01 は Required / NotRun であり、`scarecrow173/synvelis#659` は close しない。44 byte超、cap 近傍の有効 payload、allocation failure、file/FS/recovery、Authorization、製品全体はこの保証に含めない。docs index は Coordinator が統合時に整備する。

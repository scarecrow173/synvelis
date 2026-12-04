# Slice 26 gateway replay class timeout decomposition

K-GJ-01 全域は **Required / NotRun** のままである。この slice は K-GJ-01 の任意 byte coverage 行を増やすものではなく、補助 class oracle の外側 CBMC timeout を分解するものである。`replay_class_payload00_bounded`、`replay_class_payload24_bounded`、`replay_class_two_minimum_frames_bounded` の monolithic parent を削除し、それぞれ3件の outcome shard へ置き換えた。親と子は二重計上しない。全域 Sync Commit は更新しない。

## 分解と coverage

単一 frame では、格納 checksum `S`、独立 CRC `C`、wire seq `s` について `S != C`、`S = C ∧ s != 0`、`S = C ∧ s = 0` に分解した。3領域は排他的かつ網羅的である。CRC 不一致は任意の非零差分 `d` で `S = C xor d` と構成し、`d = C xor S` の一意な逆算がある。seq は BadChecksum 枝でも任意であり、同時不一致を落とさない。

two minimum frames では seq を親と同じく 0,1 に固定し、第1 CRC 不一致、第1 CRC 一致かつ第2 CRC 不一致、両方一致の3領域に分解した。末尾4 byte は任意である。`frame_outcome` は trailing outcome と共有し、production seam、wire 検査順、oracle、unwinding assertion は変更していない。[matrix](slice26-matrix.tsv) と [coverage audit](slice26-coverage-audit.json) は親3件の削除、子9件の一意性、分岐条件、実走完結を確認した。

## 実行環境と判定

正規入口は Windows x64 から WSL2 Ubuntu x86_64 の `KANI_PACKAGE=synvelis-gateway KANI_JOBS=1 KANI_HARNESS=<filter> mise run test-formal-kani`。Kani 0.68.0、CBMC 6.11.0、各 CBMC process の外側予算は300秒である。Pass は failed checks 0、`VERIFICATION:- SUCCESSFUL`、Kani Verification Time が300秒以内のものだけである。wall は compile/loading を含む。RSS は約1秒間隔の process tree sample であり正確な peak ではない。

payload24 と two minimum frames の2 lane は並列実行したため、wall/VT の小さな差から性能因果を主張しない。ただし各 CBMC process は外側300秒以内に成功した。Kani/CBMC の terse output から Symex/Solver の内部境界は一意に分離できない。

## 新規 class shard の実測

| 対象 | verdict / exit | 成功数 | VT 最大 (秒) | VT 合計 (秒) | wall (秒) |
| --- | --- | ---: | ---: | ---: | ---: |
| [payload00 baseline parent](slice26-class-payload00-baseline.log.gz) | Pass / 0 | 1 / 1 | 94.825 | 94.825 | 193.973 |
| [payload00 outcomes](slice26-class-payload00-outcomes.log.gz) | Pass / 0 | 3 / 3 | 28.184 | 79.742 | 138.324 |
| [payload24 outcomes](slice26-class-payload24-outcomes.log.gz) | Pass / 0 | 3 / 3 | 218.016 | 322.432 | 408.554 |
| [two minimum frames outcomes](slice26-class-two-minimum-outcomes.log.gz) | Pass / 0 | 3 / 3 | 99.289 | 227.292 | 304.909 |

個別 VT は accepted payload24 の218.016秒が最大で、全9件が300秒以内だった。payload00 では monolithic parent が94.825秒、分解後の最大枝が28.184秒だった。wall は compile/cache 状態と並列実行の影響を含むため VT と混同しない。

## Cost driver の分解

[cost analysis](slice26-cost-analysis.json) を正本とする。

- 入力幅と CRC: 空 payload で受理 copy を持たない拒否枝では、payload00 が約28秒、payload24 が約51〜53秒だった。この約24秒の差は、固定長44入力と38 byte CRC 入力への拡大に対応する。
- Vec/prefix model: payload24 accepted は218.016秒で、同幅拒否枝より約165秒大きい。payload00 accepted は23.623秒で拒否枝より大きくない。受理そのものではなく、大きな payload copy、Vec equality、非空 prefix 再 replay が支配的である。
- sequence 分岐: payload00/payload24 で sequence_gap と bad_checksum はほぼ同 cost だった。sequence 条件単独の増分は観測されない。
- CRC 分岐の入れ子: two minimum frames では first_bad が42.443秒、second_bad が99.289秒だった。second は第1受理、1 record prefix、第2 CRC を含む複合 cost である。
- unwind: 全対象で unwind64 固定であり controlled variation ではない。unwinding failure はなく、原因分類は timeout/OOM/内部停滞ではなく Pass である。

RSS sample の最大は baseline parent で tree 3,428,352 KiB / CBMC 2,203,956 KiB、payload24 outcomes で tree 6,718,612 KiB / CBMC 3,692,612 KiB、two minimum frames で tree 4,605,128 KiB / CBMC 2,402,308 KiB、payload00 outcomes で tree 2,149,824 KiB / CBMC 1,055,604 KiBだった。並列 lane の合計や1回の測定から性能因果を断言しない。

## Kani 回帰

| 対象 | verdict / exit | 成功数 | VT 最大 (秒) | wall (秒) |
| --- | --- | ---: | ---: | ---: |
| [len00〜09](slice26-exact-len00-09.log.gz) | Pass / 0 | 10 / 10 | 3.122 | 155.811 |
| [len10〜19](slice26-exact-len10-19.log.gz) | Pass / 0 | 10 / 10 | 28.310 | 215.510 |
| [先頭ヘッダー拒否](slice26-bad-header.log.gz) | Pass / 0 | 1 / 1 | 36.035 | 129.538 |
| [先頭フレーム不足](slice26-incomplete-first.log.gz) | Pass / 0 | 1 / 1 | 12.483 | 103.109 |
| [K-GJ-02](slice26-kgj02.log.gz) | Pass / 0 | 1 / 1 | 40.546 | 93.409 |
| [K-GJ-03](slice26-kgj03.log.gz) | Pass / 0 | 1 / 1 | 29.133 | 83.024 |
| [slice 20 代表](slice26-slice20-representative.log.gz) | Pass / 0 | 1 / 1 | 89.929 | 187.877 |
| [slice 21 代表](slice26-slice21-representative.log.gz) | Pass / 0 | 1 / 1 | 52.011 | 123.822 |
| [slice 22 代表](slice26-slice22-representative.log.gz) | Pass / 0 | 1 / 1 | 88.485 | 153.017 |
| [slice 23 代表](slice26-slice23-representative.log.gz) | Pass / 0 | 1 / 1 | 28.839 | 79.451 |
| [slice 24 代表](slice26-slice24-representative.log.gz) | Pass / 0 | 1 / 1 | 26.097 | 76.152 |
| [slice 25 代表](slice26-slice25-representative.log.gz) | Pass / 0 | 1 / 1 | 54.268 | 108.154 |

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

[Windows 実走ログ](slice26-native.log.gz)、[prek 実走ログ](slice26-prek.txt)、main 取込み後の[最終確認](slice26-postmerge-final.log.gz)。main 取込みは synvelis-player/Cargo.lock と sv127 evidence のみで、gateway/formal harness へ差分はなかった。GUI-L2 と EXT-L3 は NotApplicable。ローカル検証は変更範囲の証拠であり、統合検証は merge 後の対象 SHA の CI 証拠で判定する。

## Mutation と復元

CRC より seq を先に検査する first-outcome 優先順位変異を使った。[変異差分](slice26-crc-priority-mutation.diff)。

| lane | 変異時 | 復元後 |
| --- | --- | --- |
| Windows `mise run test-formal` | Fail / exit 101。`payload00_classification_and_nonempty_prefix` が SequenceGap を返し、期待 BadChecksum と不一致 | Pass / exit 0。gateway 63件、recording 16件 |
| WSL2 `proofs::replay_class_payload00_outcomes::bad_checksum` | Fail / exit 1、VT 32.121秒、wall 92.694秒 | Pass / exit 0、VT 26.379秒、wall 70.904秒 |

baseline/復元後の `journal.rs` SHA256 は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC`、変異時は `CD0149C9F0BAB72A36790F1A88C42F547889AE2B7CE16EE63C69A1E8A49CBEDA` だった。復元後 `git diff --quiet` は exit 0。script 修正前の wrapper は復元確認後に unbound variable で停止したため、post-revert native/Kani は同じ復元済み source に対して手続きを続行して記録した。[native 実走](slice26-mutation-native.log.gz)、[Kani 変異時](slice26-mutant-class-p00-bad-crc.log.gz)、[Kani 復元後](slice26-postrevert-class-p00-bad-crc.log.gz) を参照する。

## 残件

全域 K-GJ-01 は Required / NotRun であり、`scarecrow173/synvelis#659` は close しない。44 byte超、cap 近傍の有効 payload、allocation failure、file/FS/recovery、Authorization、製品全体はこの保証に含めない。docs index は Coordinator が統合時に整備する。

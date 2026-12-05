# Slice 31 gateway replay short-tail parent generalization

K-GJ-01 全域は **Required / NotRun** のままである。この slice は `trailing::p07::t00`（n=27）、`trailing::p12::t08`（n=40）、`trailing::p03::t15`（n=38）を、既存の short-tail outcome helper でそれぞれ3件の child shard へ分解した。親行と子行は二重計上しない。全域 Sync Commit は更新しない。

## 分解と coverage

各 parent は、完全な先頭フレームについて格納 checksum `S`、独立 CRC `C`、wire seq `s` を `S != C`、`S = C ∧ s != 0`、`S = C ∧ s = 0` に分解した。3領域は排他的かつ網羅的である。CRC 不一致は任意の非零差分 `d` で `S = C xor d` と構成し、payload と残り byte は任意である。`T < 16` では受理後に第2ヘッダーへ到達せず、`T=0` では `CleanEnd`、`T>0` では `TornTail` で停止する。

[target audit](slice31-target-audit.json) は、dispatch 時点の再計算として slice18 の short-tail parent 280件のうち23件が分解済み、未分解257件のうち3件が monolithic Pass/診断済み、254件が Required / NotRun の分解候補だったことを記録する。選択した3件は trailing parent に存在し、変更前の outcomes macro 一覧と既存 child filter に重複がなかった。[matrix](slice31-matrix.tsv) と [coverage audit](slice31-coverage-audit.json) は、slice 30 の475行から親3行を外した472行へ子9行を加えた481行、147 Pass・334 Required / NotRunを確認した。production seam、wire 検査順、oracle、unwinding assertion は変更していない。

freeze した exact child shard ID は `trailing::outcomes::p07_t00::{first_bad_checksum,first_sequence_gap,first_accepted}`、`trailing::outcomes::p12_t08::{first_bad_checksum,first_sequence_gap,first_accepted}`、`trailing::outcomes::p03_t15::{first_bad_checksum,first_sequence_gap,first_accepted}` である。proof code の変更は `outcomes.rs` への macro invocation 3件だけであり、monolithic parent harness は残した。

## 実行環境と判定

正規入口は Windows x64 から WSL2 Ubuntu x86_64 の `KANI_PACKAGE=synvelis-gateway KANI_JOBS=1 KANI_HARNESS=<filter> mise run test-formal-kani`。Kani 0.68.0、CBMC 6.11.0、各 CBMC process の外側予算は300秒である。Pass は failed checks 0、`VERIFICATION:- SUCCESSFUL`、Kani Verification Time が300秒以内のものだけである。wall は compile/loading を含む。RSS は約1秒間隔の process tree sample であり正確な peak ではない。

proof ledger の `target_sha` は dispatch base `4b9e28ec5b98591f3e8f72ec367afb81b4e7d4d1` であり、実行時の exact な対象内容は source/harness hash で固定する。`journal.rs` SHA256 は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC`、`trailing.rs` SHA256 は `A357A56DF4D0B6F500161382CF71A5C4D88CB376173AD97B03D7EF881EC47911`、`outcomes.rs` SHA256 は `69BEFEA9AC649257ED45E16C5F6599A84A58DE5608431744CE90C0EE696A0AD2` である。最終確認時点の `origin/main` も `4b9e28ec5b98591f3e8f72ec367afb81b4e7d4d1` で、追加 merge はなかった。

初回の representative 回帰では slice20〜24 が Pass し、slice25〜30 は verification 出力へ到達しない exit 15/1 の infrastructure incomplete になった。調査中に WSL では 17:31 の CBMC OOM kill（[OOM excerpt](slice31-wsl-oom-excerpt.txt)）、その後の distro 停止と 18:05 の再起動（[restart excerpt](slice31-wsl-restart-excerpt.txt)）を確認した。中断後の partial/stale Kani artifact も zero-match を起こしたため cache を再構築し、WSL 再起動後は representative を厳密に直列実行した。これらの未完走を Pass とはしていない。実行中には本 slice 以外の `al-media` Kani/CBMC process も同一 WSL 上で約4.8 GiB RSSまで観測され（[process snapshot](slice31-wsl-kani-processes.txt)）、runner resource saturation の外部要因として記録する。ただし因果の全部を外部 process だけへ帰因せず、初回の並列実行と CBMC 自体の memory 使用も条件として扱う。

## 新規 child shard の実測

| 対象 | verdict / exit | 成功数 | VT 最大 (秒) | VT 合計 (秒) | wall (秒) |
| --- | --- | ---: | ---: | ---: | ---: |
| [P07/T00 outcomes](slice31-p07-t00.log.gz) | Pass / 0 | 3 / 3 | 90.656 | 164.305 | 273.500 |
| [P12/T08 outcomes](slice31-p12-t08.log.gz) | Pass / 0 | 3 / 3 | 203.455 | 343.193 | 426.394 |
| [P03/T15 outcomes](slice31-p03-t15.log.gz) | Pass / 0 | 3 / 3 | 127.166 | 227.320 | 312.612 |

個別 VT の最大は203.455秒、9件合計は734.818秒で、全9件が300秒以内に Pass した。unwinding failure、OOM、zero-match は coverage 判定に使った complete group では観測しなかった。parent lane の RSS sample 最大は tree 4,565,092 KiB、CBMC 2,217,664 KiBだった。`P12/T08` lane は他 lane と資源が重なった時期を含むため、parent 間の VT 差を入力形状だけへ帰因しない。

## Cost driver の分解

- 受理枝: 3 parent とも accepted が最大で、90.656秒・203.455秒・127.166秒だった。payload copy、Vec equality、非空 prefix 再 replay が主要な cost であるという既存仮説と矛盾しない。
- 拒否枝: `P07/T00` は bad checksum 38.946秒、sequence gap 34.703秒。`P12/T08` は85.965秒・53.773秒、`P03/T15` は42.294秒・57.860秒だった。実行時の並列/外部負荷差があるため、CRC 条件と sequence 条件の大小関係だけから性能因果を主張しない。
- 入力幅: n=27/40/38 の3点では accepted は単調でない。同一 helper の形状差を示すが、入力幅と cost の一般則とは断定しない。
- unwind: 新規 trailing outcome shard は unwind48 固定であり controlled variation ではない。unwinding failure はなく、各 shard は Pass である。

## Kani 回帰

| 対象 | verdict / exit | 成功数 | VT 最大 (秒) | wall (秒) |
| --- | --- | ---: | ---: | ---: |
| [len00〜09](slice31-exact-len00-09.log.gz) | Pass / 0 | 10 / 10 | 2.446 | 170.322 |
| [len10〜19](slice31-exact-len10-19.log.gz) | Pass / 0 | 10 / 10 | 83.463 | 393.389 |
| [先頭ヘッダー拒否](slice31-bad-header.log.gz) | Pass / 0 | 1 / 1 | 13.030 | 194.574 |
| [先頭フレーム不足](slice31-incomplete-first.log.gz) | Pass / 0 | 1 / 1 | 14.158 | 196.920 |
| [K-GJ-02](slice31-kgj02.log.gz) | Pass / 0 | 1 / 1 | 53.547 | 202.531 |
| [K-GJ-03](slice31-kgj03.log.gz) | Pass / 0 | 1 / 1 | 36.541 | 182.074 |
| [class payload00 bad_checksum](slice31-class-p00-bad-checksum.log.gz) | Pass / 0 | 1 / 1 | 38.119 | 136.956 |
| [slice 20 代表](slice31-slice20-representative.log.gz) | Pass / 0 | 1 / 1 | 84.053 | 273.114 |
| [slice 21 代表](slice31-slice21-representative.log.gz) | Pass / 0 | 1 / 1 | 102.785 | 292.993 |
| [slice 22 代表](slice31-slice22-representative.log.gz) | Pass / 0 | 1 / 1 | 159.189 | 351.708 |
| [slice 23 代表](slice31-slice23-representative.log.gz) | Pass / 0 | 1 / 1 | 49.067 | 236.723 |
| [slice 24 代表](slice31-slice24-representative.log.gz) | Pass / 0 | 1 / 1 | 43.246 | 263.970 |
| [slice 25 代表](slice31-slice25-representative-final.log.gz) | Pass / 0 | 1 / 1 | 165.279 | 355.379 |
| [slice 26 代表](slice31-slice26-representative-final.log.gz) | NotRun / 1 | 0 / 1 | - | 452.782 |
| [slice 27 代表](slice31-slice27-representative-final.log.gz) | NotRun / 1 | 0 / 1 | - | 482.184 |
| [slice 28 代表](slice31-slice28-representative-final.log.gz) | Pass / 0 | 1 / 1 | 119.262 | 434.340 |
| [slice 29 代表](slice31-slice29-representative-final.log.gz) | Pass / 0 | 1 / 1 | 53.180 | 111.674 |
| [slice 30 代表](slice31-slice30-representative-final.log.gz) | Pass / 0 | 1 / 1 | 32.002 | 93.217 |

slice26 代表と slice27 代表の直列 lane は外側 CBMC timeout（exit 15）で NotRun であり、proof failure ではない。両 lane とも harness match 後に verification result を出さず、process sample では CBMC が300秒 budget 中ほぼ連続して CPU を消費した（slice26: 300.5秒間で314.0 CPU秒、slice27: 300.1秒間で313.5 CPU秒）。この未完走を Pass とはしていない。wall は compile、Kani metadata 生成、直列 lane 間の cache 状態、および同一 WSL 上の外部 CBMC 負荷を含む。Pass と記録したものは全て300秒以内であり、性能因果は主張しない。回帰 lane の RSS sample 最大は tree 4,098,152 KiB、CBMC 3,694,472 KiBだった。各 invocation の対象 SHA、source hash、VT、RSS は [proof ledger](formal-proof-runs.jsonl) に記録する。slice26 class oracle は任意 byte coverage 行へ含めない。

## Windows OS-L1

| コマンド | exit | 結果 |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | NotRun。Windows OS error 206 |
| `mise exec -- cargo fmt -p synvelis-gateway -- --check` | 0 | Pass。package 補助証拠 |
| `mise run check synvelis-gateway` | 0 | Pass |
| `mise run lint synvelis-gateway` | 0 | Pass |
| `mise run test synvelis-gateway` | 0 | Pass |
| `mise run test-formal` | 0 | Pass。gateway 63件、recording/formal journal 16件 |
| `mise exec -- prek run --all-files` | 0 | Pass |

[Windows 実走ログ](slice31-native.log.gz) と [prek 実走ログ](slice31-prek.log.gz) を参照する。GUI-L2 と EXT-L3 は NotApplicable。ローカル検証は変更範囲の証拠であり、統合検証は merge 後の対象 SHA の CI 証拠で判定する。

## Mutation と復元

CRC より seq を先に検査する first-outcome 優先順位変異を使った。[変異差分](slice31-crc-priority-mutation.diff)。初回 mutant Kani は WSL/cache 不安定期の zero-match で detection evidence に使えなかったため、その incomplete artifact を残した上で、WSL 再起動後の cache warm な状態で同じ mutant を再注入して再確認した。

| lane | 変異時 | 復元後 |
| --- | --- | --- |
| Windows `mise run test-formal` | Fail / exit 101。`payload00_classification_and_nonempty_prefix` が SequenceGap を返し、期待 BadChecksum と不一致 | Pass / exit 0。gateway 63件、recording/formal journal 16件 |
| WSL2 `trailing::outcomes::p07_t00::first_bad_checksum` | Fail / exit 1、VT 46.033秒、wall 142.708秒、1 failed check / counterexample（[log](slice31-mutant-p07-first-crc-retry.log.gz)） | Pass / exit 0、VT 105.181秒、wall 264.586秒（[log](slice31-postrevert-p07-first-crc.log.gz)） |

baseline/復元後の `journal.rs` SHA256 は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC`、変異時は `CD0149C9F0BAB72A36790F1A88C42F547889AE2B7CE16EE63C69A1E8A49CBEDA` だった。復元後 `git diff --quiet` は exit 0 で、source hash は byte-for-byte に一致した。2回目の mutant 確認後に戻した最終 source hash も同じ baseline へ一致したため、同一 byte 列に対する1回目 revert後の native/Kani Pass を post-revert evidence として使う。[native 実走](slice31-mutation-native.log.gz) を参照する。mutation ledger の verdict は `killed` である。

## pstack Verification 分類

- Runtime Verification: Pass。Windows OS-L1 の package/native lane と mutation/revert 後の `mise run test-formal` が実走 Pass した。`mise run fmt-check` だけは Windows OS error 206 の環境制限で NotRun とし、package 限定の rustfmt check を補助証拠にした。
- Formal Verification: Pass（今回追加した bounded child shard に限定）。新規9件、len00〜19、先頭拒否2件、class outcome 代表、K-GJ-02/03、slice 20〜25代表、slice28〜30代表、mutation/revert の selective Kani が実走し、Pass と記録したものは failed checks 0・`VERIFICATION:- SUCCESSFUL`・VT 300秒以内を満たす。slice26/27代表 regression は Resource Limit / NotRun であり、proof failure ではないが Pass にもしない。全域 K-GJ-01 は Required / NotRun のままである。
- session-subagent: NotRun。quota escalation 回避のユーザー指定に従い、swarm・poteto-agent・interrogate・arena 等の session-subagent は使わず、親セッションで direct に調査・編集・検証した。

## 残件

全域 K-GJ-01 は Required / NotRun であり、`scarecrow173/synvelis#659` は close しない。44 byte超、cap 近傍の有効 payload、allocation failure、file/FS/recovery、Authorization、製品全体はこの保証に含めない。docs index は Coordinator が統合時に整備する。

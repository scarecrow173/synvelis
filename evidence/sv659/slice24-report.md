# Slice 24 gateway replay の short-tail parent 一般化

K-GJ-01 全域は **Required / NotRun**。slice 23 の439行のうち Required / NotRun だった `trailing::p01::t00`、`trailing::p06::t08`、`trailing::p10::t14` の3行を外し、各3件の子へ置き換えた。436行と [置換する9行](slice24-matrix.tsv) を合わせた445行で0〜44 byteの入力領域を覆う。親3行は実行状態として Required / NotRun のまま扱い、diagnostic parent run は集計しない。[coverage audit](slice24-coverage-audit.json) は行数、親行の状態、filter の一意性、分割形状、子9件の実走完結を確認した。全域 Sync Commit は更新しない。

行数 accounting では、slice 23 の84 Pass・355 Required / NotRunから親3行の Required / NotRunを外し、子9行の Passを加える。したがって93 Pass・352 Required / NotRun、合計445行である。残り352件は coverage 集計上 Required / NotRun であり、実行済みと読み替えない。

## 対象選定と分割した仕組み

[target audit](slice24-target-audit.json) は、`T < 16` の未分解 parent から `P01/T00`（n=21）、`P06/T08`（n=34）、`P10/T14`（n=44）を選んだ根拠を記録する。`P00/T00` は slice 23 で分解済みなので、固定長入力の下端はその次の `P01/T00` とした。`P06/T08` は中間、`P10/T14` は `P+T=24` の最大入力長境界を代表する。3件とも slice 23 後の coverage 上 Required / NotRun であり、既存 child filter との重複はない。

slice 20 の short-tail helper は変更せず、既存 macro invocation を3件追加した。`T < 16` では先頭フレーム受理後の残り byte はヘッダー未満なので、第2ヘッダーの解釈へ進まない。受理枝の停止理由は `T=0` なら `CleanEnd`、`1 <= T <= 15` なら `TornTail` である。先頭拒否では残り byte を読まない。

各 parent を先頭フレームの CRC 不一致、seq 不一致、受理の3件に分けた。完全な先頭フレームについて、格納 checksum `S`、独立 CRC `C`、wire seq `s` とすると、`S != C`、`S = C ∧ s != 0`、`S = C ∧ s = 0` は排他的かつ網羅的である。CRC 不一致は非零差分 `d` による `S = C xor d` で構成し、payload と残り byte は任意に残す。seq 不一致と受理では正しい CRC を書き込むので、CRC 不一致との重なりを除外している。

production seam、wire 検査順、oracle、unwinding assertion は変更していない。`journal.rs` は変更せず、baseline/post-revert SHA256 は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC` である。

## 実行環境と判定

正規入口は Windows x64 から WSL2 Ubuntu x86_64 の `KANI_PACKAGE=synvelis-gateway KANI_JOBS=1 KANI_HARNESS=<filter> mise run test-formal-kani`。Kani は0.68.0、CBMC は6.11.0で、各 CBMC process に外側300秒を適用する。Pass は failed checks が0、`VERIFICATION:- SUCCESSFUL`、Kani Verification Time が300秒以内の子だけである。wall は compile/loading を含む。1回ずつの測定であり、性能改善または退行の因果とは記録しない。

parent proof と回帰の code target は `10f2ec5e3ccc70356b03db4b54f8f86877eb83de`、mutation/post-revert の target は `61924d926ac718b9a6dd0aace32f9496e07d2485` である。後者は main 取込みの merge commit と証跡 commit を経た descendant だが、production seam と formal harness は変わっていない。outcome harness hash は各 target で `C5C7246CD27E49B302995122F78F7476EBEE788F0F309BBDF9BE1BCE68949DC4`、trailing harness hash は `A357A56DF4D0B6F500161382CF71A5C4D88CB376173AD97B03D7EF881EC47911` と一致する。各 invocation の SHA/hash は [proof ledger](formal-proof-runs.jsonl) に記録する。

parent3件と回帰 lane は並行して実行した。wall と RSS は lane ごとの実測だが、並行実行の単純和や比較から性能因果を主張しない。RSS は約1秒間隔で採取した process tree の値で、正確な peak ではない。通常 lane で OOM、unwinding failure、内部停滞は観測されなかった。既存 class の初回実行だけ外側 CBMC timeout が発生し、再実行で8/8件 Pass した。

## 新規 shard の実測

| 対象 | verdict / exit | 成功数 | VT 最大 (秒) | VT 合計 (秒) | wall (秒) |
| --- | --- | ---: | ---: | ---: | ---: |
| [P01/T00](slice24-p01-t00.log.gz) | Pass / 0 | 3 / 3 | 66.918 | 163.878 | 213.754 |
| [P06/T08](slice24-p06-t08.log.gz) | Pass / 0 | 3 / 3 | 93.324 | 224.948 | 277.174 |
| [P10/T14](slice24-p10-t14.log.gz) | Pass / 0 | 3 / 3 | 124.923 | 249.293 | 309.835 |

子9件はすべて300秒以内に Pass した。VT 合計は638.119秒、3 invocation の wall 合計は800.763秒である。wall 合計は並行実行された invocation の単純和であり、実 elapsed ではない。親行は coverage に二重計上しない。この結果が示すのは、同じ short-tail helper を別 `(P,T)` parent へ coverage-preserving に適用でき、最大枝 cost を124.923秒に抑えられたことである。

## Kani 回帰

| 対象 | verdict / exit | 成功数 | VT 最大 (秒) | wall (秒) |
| --- | --- | ---: | ---: | ---: |
| [len00〜09](slice24-short00.log.gz) | Pass / 0 | 10 / 10 | 3.160 | 144.624 |
| [len10〜19](slice24-short10.log.gz) | Pass / 0 | 10 / 10 | 38.620 | 240.439 |
| [先頭ヘッダー拒否](slice24-bad-header.log.gz) | Pass / 0 | 1 / 1 | 51.385 | 285.954 |
| [先頭フレーム不足](slice24-incomplete.log.gz) | Pass / 0 | 1 / 1 | 46.607 | 254.619 |
| [既存 class 初回](slice24-class.log.gz) | NotRun / 1 | 1 Pass + 1 timeout / 2 到達 | 259.331 | 697.469 |
| [既存 class 再実行](slice24-class-retry.log.gz) | Pass / 0 | 8 / 8 | 263.995 | 1589.344 |
| [K-GJ-02](slice24-kgj02.log.gz) | Pass / 0 | 1 / 1 | 39.281 | 108.515 |
| [K-GJ-03](slice24-kgj03.log.gz) | Pass / 0 | 1 / 1 | 30.046 | 81.141 |
| [slice 20 代表 P20/T04 first BadChecksum](slice24-slice20-short.log.gz) | Pass / 0 | 1 / 1 | 61.999 | 133.124 |
| [slice 21 代表 P00/T16 accepted DeclaredLength](slice24-slice21-terminal.log.gz) | Pass / 0 | 1 / 1 | 51.004 | 106.768 |
| [slice 22 代表 P01/T17 accepted BadVersion](slice24-slice22-terminal.log.gz) | Pass / 0 | 1 / 1 | 91.930 | 148.292 |
| [slice 23 代表 P05/T07 first SequenceGap](slice24-slice23-short.log.gz) | Pass / 0 | 1 / 1 | 30.603 | 80.585 |

既存 class の初回実行では `replay_class_two_minimum_frames_bounded` が VT259.331秒で Pass したあと、`replay_class_payload24_bounded` の CBMC process が外側300秒で停止し、残り6件へ到達しなかった。これは証明反例ではなく Resource Limit / external CBMC timeout なので Required / NotRun として扱う。再実行では8/8件が300秒以内に Pass し、VT 最大は `replay_class_bad_version_bounded` の263.995秒だった。初回と再実行の差には並行 lane、cache 状態、実行順の影響が混ざるため、性能退行または改善の因果とは記録しない。

## Windows OS-L1

| コマンド | exit | 結果 |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | NotRun。Windows OS error 206 |
| `mise exec -- cargo fmt -p synvelis-gateway -- --check` | 0 | Pass。整形の package 補助証拠 |
| `mise run check synvelis-gateway` | 0 | Pass |
| `mise run lint synvelis-gateway` | 0 | Pass |
| `mise run test synvelis-gateway` | 0 | Pass |
| `mise run test-formal` | 0 | Pass。gateway 63件、recording 16件 |
| `mise exec -- prek run --all-files` | 0 | Pass |

[Windows 実走ログ](slice24-native.log.gz) と [prek 実走ログ](slice24-prek.txt)。Windows lane は最新 main 取込み後の `0fb839791abc9ffb4baaa1cfcb495a511c2426eb` で再実行した。GUI-L2 と EXT-L3 は NotApplicable。ローカル検証は変更範囲の証拠であり、統合検証は merge 後の対象 SHA の CI 証拠で判定する。

## Mutation と復元

先頭フレームの検査で seq 不一致を CRC 不一致より先に返す変異を使った。[変異差分](slice24-crc-priority-mutation.diff)。

| lane | 変異時 | 復元後 |
| --- | --- | --- |
| Windows `mise run test-formal` | Fail / exit 101。`payload00_classification_and_nonempty_prefix` が `SequenceGap` を返し、期待 `BadChecksum` と不一致 | Pass / exit 0。gateway 63件、recording 16件 |
| WSL2 `outcomes::p01_t00::first_bad_checksum` | Fail / exit 1、1/688 failed、VT 22.462秒、wall 73.535秒 | Pass / exit 0、0/688 failed、VT 24.156秒、wall 68.377秒 |

変異時の `journal.rs` SHA256 は `CD0149C9F0BAB72A36790F1A88C42F547889AE2B7CE16EE63C69A1E8A49CBEDA`、復元後は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC` で、`git diff --quiet` は exit 0だった。[native 実走](slice24-mutation-native.log.gz)、[Kani 変異時](slice24-mutant-p01-first-crc.log.gz)、[Kani 復元後](slice24-postrevert-p01-first-crc.log.gz)、[mutation ledger](mutation-runs.jsonl) を参照する。

## Cost と計測上の注意

新規 parent3件、回帰11件と既存 class 再実行1件、mutation/post-revert2件の canonical Kani invocation 合計は17件で、shell wall の単純和は4813.547秒、Kani Verification Time の合計は2791.763秒だった。これらは compile/loading、初回 class timeout、mutation 実験を含み、並行 lane の単純和である。採取された process tree RSS の最大は parent P10/T14 で4,591,136 KiB、既存 class 再実行で8,904,024 KiB、post-revert P01/T00 で1,309,768 KiBだった。CBMC process の採取最大は既存 class 再実行で5,480,964 KiBだった。約1秒間隔の sample であり正確な peak ではない。初回 class の外側 CBMC timeout を除き、OOM、unwinding failure、内部停滞は観測されなかったが、この1回の計測から今後の完走を保証しない。

## 残件

全域 K-GJ-01 はまだ Required / NotRun であり、`scarecrow173/synvelis#659` は close しない。残る352件の固定長 parent、他の `(P,T)` short-tail parent、第2ヘッダー拒否、第2フレーム不足、44 byte超、cap 近傍、allocation failure、file/FS/recovery、Authorization はこの保証に含めない。docs index は Coordinator が統合時に整備する。

# Slice 25 gateway replay の short-tail parent 一般化

K-GJ-01 全域は **Required / NotRun**。slice 24 の445行のうち Required / NotRun だった `trailing::p02::t00`、`trailing::p07::t08`、`trailing::p08::t15` の3行を外し、各3件の子へ置き換えた。442行と [置換する9行](slice25-matrix.tsv) を合わせた451行で0〜44 byteの入力領域を覆う。親3行は実行状態として Required / NotRun のまま扱い、diagnostic parent run は集計しない。[coverage audit](slice25-coverage-audit.json) は行数、親行の状態、filter の一意性、分割形状、子9件の実走完結を確認した。全域 Sync Commit は更新しない。

行数 accounting では、slice 24 の93 Pass・352 Required / NotRunから親3行の Required / NotRunを外し、子9行の Passを加える。したがって102 Pass・349 Required / NotRun、合計451行である。残り349件は coverage 集計上 Required / NotRun であり、実行済みと読み替えない。

## 対象選定と分割した仕組み

[target audit](slice25-target-audit.json) は、`T < 16` の未分解 parent から `P02/T00`（n=22）、`P07/T08`（n=35）、`P08/T15`（n=43）を選んだ根拠を記録する。`P02/T00` は `T=0` の下端に近い形状、`P07/T08` は payload と tail が混在する中間形状、`P08/T15` は `T=15` の short-tail 境界を代表する。3件とも slice 24 後の coverage 上 Required / NotRun であり、既存 child filter との重複はない。

slice 20 の short-tail helper は変更せず、既存 macro invocation を3件追加した。`T < 16` では先頭フレーム受理後の残り byte はヘッダー未満なので、第2ヘッダーの解釈へ進まない。受理枝の停止理由は `T=0` なら `CleanEnd`、`1 <= T <= 15` なら `TornTail` である。先頭拒否では残り byte を読まない。

各 parent を先頭フレームの CRC 不一致、seq 不一致、受理の3件に分けた。完全な先頭フレームについて、格納 checksum `S`、独立 CRC `C`、wire seq `s` とすると、`S != C`、`S = C ∧ s != 0`、`S = C ∧ s = 0` は排他的かつ網羅的である。CRC 不一致は非零差分 `d` による `S = C xor d` で構成し、payload と残り byte は任意に残す。seq 不一致と受理では正しい CRC を書き込むので、CRC 不一致との重なりを除外している。

production seam、wire 検査順、oracle、unwinding assertion は変更していない。`journal.rs` は mutation 実験の間だけ変更し、baseline/post-revert SHA256 は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC` で一致した。

## 実行環境と判定

正規入口は Windows x64 から WSL2 Ubuntu x86_64 の `KANI_PACKAGE=synvelis-gateway KANI_JOBS=1 KANI_HARNESS=<filter> mise run test-formal-kani`。Kani は0.68.0、CBMC は6.11.0で、各 CBMC process に外側300秒を適用する。Pass は failed checks が0、`VERIFICATION:- SUCCESSFUL`、Kani Verification Time が300秒以内の子だけである。wall は compile/loading を含む。1回ずつの測定であり、性能改善または退行の因果とは記録しない。

parent proof と回帰の code target は `3382e78b9deedb77b13cc0e4a7b62a6a04108396`、mutation は merge commit `6820174aca40898db572a1fb0db6f04fdbafaf18` で開始し、post-revert Kani は証跡 commit を含む `e8ec58c0b5d24dc7df9ebf6533670afe738548f1` で実行した。これらの間で production seam と formal harness は変わっていない。outcome harness hash は `DE32324899D84A3684A9728FD59ACEC8D2087904EE08B011F23224997D9850B5`、trailing harness hash は `A357A56DF4D0B6F500161382CF71A5C4D88CB376173AD97B03D7EF881EC47911` である。各 invocation の SHA/hash は [proof ledger](formal-proof-runs.jsonl) に記録する。

parent3件と回帰 lane は並行して実行した。wall と RSS は lane ごとの実測だが、並行実行の単純和や比較から性能因果を主張しない。RSS は約1秒間隔で採取した process tree の値で、正確な peak ではない。通常 lane で OOM、unwinding failure、内部停滞は観測されなかった。既存 class では外側 CBMC timeout が発生し、その lane は Required / NotRun として記録した。

## 新規 shard の実測

| 対象 | verdict / exit | 成功数 | VT 最大 (秒) | VT 合計 (秒) | wall (秒) |
| --- | --- | ---: | ---: | ---: | ---: |
| [P02/T00](slice25-p02-t00.log.gz) | Pass / 0 | 3 / 3 | 59.241 | 117.342 | 235.427 |
| [P07/T08](slice25-p07-t08.log.gz) | Pass / 0 | 3 / 3 | 72.991 | 145.605 | 266.654 |
| [P08/T15](slice25-p08-t15.log.gz) | Pass / 0 | 3 / 3 | 85.594 | 165.077 | 286.870 |

子9件はすべて300秒以内に Pass した。VT 合計は428.024秒、3 invocation の wall 合計は788.951秒である。wall 合計は並行実行された invocation の単純和であり、実 elapsed ではない。親行は coverage に二重計上しない。この結果が示すのは、同じ short-tail helper を別 `(P,T)` parent へ coverage-preserving に適用でき、最大枝 cost を85.594秒に抑えられたことである。

## Kani 回帰

| 対象 | verdict / exit | 成功数 | VT 最大 (秒) | wall (秒) |
| --- | --- | ---: | ---: | ---: |
| [len00〜09](slice25-short00.log.gz) | Pass / 0 | 10 / 10 | 1.278 | 93.691 |
| [len10〜19](slice25-short10.log.gz) | Pass / 0 | 10 / 10 | 34.969 | 259.528 |
| [先頭ヘッダー拒否](slice25-bad-header.log.gz) | Pass / 0 | 1 / 1 | 14.658 | 66.610 |
| [先頭フレーム不足](slice25-incomplete.log.gz) | Pass / 0 | 1 / 1 | 29.079 | 122.166 |
| [既存 class](slice25-class.log.gz) | NotRun / 1 | 2件到達後に timeout / 3件到達 | 264.581 | 948.487 |
| [K-GJ-02](slice25-kgj02.log.gz) | Pass / 0 | 1 / 1 | 165.072 | 281.661 |
| [K-GJ-03](slice25-kgj03.log.gz) | Pass / 0 | 1 / 1 | 26.405 | 340.931 |
| [slice 20 代表 P20/T04 first BadChecksum](slice25-slice20-short.log.gz) | Pass / 0 | 1 / 1 | 44.392 | 95.747 |
| [slice 21 代表 P00/T16 accepted DeclaredLength](slice25-slice21-terminal.log.gz) | Pass / 0 | 1 / 1 | 45.020 | 95.820 |
| [slice 22 代表 P01/T17 accepted BadVersion](slice25-slice22-terminal.log.gz) | Pass / 0 | 1 / 1 | 89.478 | 145.504 |
| [slice 23 代表 P05/T07 first SequenceGap](slice25-slice23-short.log.gz) | Pass / 0 | 1 / 1 | 32.118 | 87.592 |

既存 class では `replay_class_two_minimum_frames_bounded` が VT264.581秒、`replay_class_payload24_bounded` が VT242.528秒まで進み、3件目 `replay_class_payload00_bounded` の CBMC process が外側300秒で停止した。残り5件へ到達しなかった。これは証明反例ではなく Resource Limit / external CBMC timeout なので Required / NotRun として扱う。slice 24 では同じ class が8/8件 Pass している。今回の timeout には並行 lane と cache 状態の影響が混ざるため、性能退行の因果とは記録しない。次の分解候補は、class lane を単独で再実行しても外側 timeout が再現する場合に、payload00/cap 系の class parent を個別 shard へ分けることである。

## Windows OS-L1

| コマンド | exit | 結果 |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | NotRun。Windows OS error 206 |
| `mise exec -- cargo fmt -p synvelis-gateway -- --check` | 0 | Pass。整形の package 補助証拠 |
| `mise run check synvelis-gateway` | 0 | Pass |
| `mise run lint synvelis-gateway` | 0 | Pass |
| `mise run test synvelis-gateway` | 0 | Pass |
| `mise run test-formal` | 0 | Pass。gateway 63件、recording 16件。mutation post-revert lane で確認 |
| `mise exec -- prek run --all-files` | 0 | Pass |

[Windows 実走ログ](slice25-final-native.log.gz)、baseline の [Windows 実走ログ](slice25-native.log.gz)、[prek 実走ログ](slice25-prek.txt)。Windows final lane は最新 main 取込みと regression 証跡 commit を含む `e8ec58c0b5d24dc7df9ebf6533670afe738548f1` で実行した。GUI-L2 と EXT-L3 は NotApplicable。ローカル検証は変更範囲の証拠であり、統合検証は merge 後の対象 SHA の CI 証拠で判定する。

## Mutation と復元

ヘッダー未満の trailing bytes を `TornTail` ではなく `BadMagic` へ誤分類する変異を使った。[変異差分](slice25-short-tail-mutation.diff)。

| lane | 変異時 | 復元後 |
| --- | --- | --- |
| Windows `mise run test-formal` | Fail / exit 101。`minimum_frames_leave_a_terminal_classification_attempt` など4件が `BadMagic` を返し、期待 `TornTail` と不一致 | Pass / exit 0。gateway 63件、recording 16件 |
| WSL2 `outcomes::p07_t08::first_accepted` | Fail / exit 1、1/689 failed、VT 46.313秒、wall 113.595秒 | Pass / exit 0、0/689 failed、VT 77.566秒、wall 128.909秒 |

変異時の `journal.rs` SHA256 は `81B839FFEA45B8C00D4427E6DC24CCF2744E9797D977045D56458E235CA021EC`、復元後は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC` で、`git diff --quiet` は exit 0だった。[native 実走](slice25-mutation-native.log.gz)、[Kani 変異時](slice25-mutant-p07-t08-first-accepted.log.gz)、[Kani 復元後](slice25-postrevert-p07-t08-first-accepted.log.gz)、[mutation ledger](mutation-runs.jsonl) を参照する。変異時に proptest が生成した regression seed は人工変異専用なので commit せず削除した。

## Cost と計測上の注意

新規 parent3件、回帰11件、mutation/post-revert2件の canonical Kani invocation 合計は16件で、shell wall の単純和は3569.192秒、Kani Verification Time の合計は1632.432秒だった。これらは compile/loading、既存 class timeout、mutation 実験を含み、並行 lane の単純和である。採取された process tree RSS の最大は既存 class で7,707,544 KiB、CBMC process の採取最大も既存 class で5,112,176 KiBだった。約1秒間隔の sample であり正確な peak ではない。既存 class の外側 CBMC timeout を除き、OOM、unwinding failure、内部停滞は観測されなかったが、この1回の計測から今後の完走を保証しない。

## 残件

全域 K-GJ-01 はまだ Required / NotRun であり、`scarecrow173/synvelis#659` は close しない。残る349件の固定長 parent、他の `(P,T)` short-tail parent、第2ヘッダー拒否、第2フレーム不足、44 byte超、cap 近傍、allocation failure、file/FS/recovery、Authorization はこの保証に含めない。既存 class lane は外側 CBMC timeout で Required / NotRun のまま残る。docs index は Coordinator が統合時に整備する。

# Slice 22 gateway replay の header-only terminal parent 一般化

K-GJ-01 全域は **Required / NotRun**。slice 21 の421行のうち Required / NotRun だった `trailing::p01::t17` と `trailing::p02::t18` の2行を外し、各7件の子へ置き換えた。419行と [置換する14行](slice22-matrix.tsv) を合わせた433行で0〜44 byteの入力領域を覆う。親2行は実行状態として Required / NotRun のまま扱い、diagnostic parent run は集計しない。[coverage audit](slice22-coverage-audit.json) は行数、親行の状態、filter の一意性、分割形状、子14件の実走完結を確認した。全域 Sync Commit は更新しない。

行数 accounting では、slice 21 の61 Pass・360 Required / NotRunから親2行の Required / NotRunを外し、子14行の Passを加える。したがって75 Pass・358 Required / NotRun、合計433行である。残り358件は coverage 集計上 Required / NotRun であり、実行済みと読み替えない。

## 対象選定と分割した仕組み

[target audit](slice22-target-audit.json) は、`T = 16..=19` の未分解 parent から `P01/T17`（n=38）と `P02/T18`（n=40）を選んだ根拠を記録する。両方とも slice 21 後の coverage 上 Required / NotRun であり、同じ helper が先頭 CRC 不一致、先頭 seq 不一致、受理後の bad magic、bad version、bad reserved、declared length、truncated payload-or-crc を落とさず生成できる。既存 child filter との重複はない。

macro の形状検査は `valid_header_without_crc_shape` へ集約し、`16 <= T <= 19` と `P + T <= 24` を compile-time 制約にした。後者は `n = 20 + P + T <= 44` と同値である。`T = 16..=19` では、先頭フレーム受理後に第2ヘッダー16 byteを読めるが、payload 長0のフレームでも CRC field まで20 byte必要なので第2フレームは必ず収まらない。したがって terminal は第2 CRC/seq へ進まず、magic、version、reserved、宣言長、残量不足で決まる。

各 parent を次の7件に分けた。先頭フレームは CRC 不一致、seq 不一致、受理に分ける。先頭拒否の2件では後続 byte を読まないため第2ヘッダーは任意のままである。先頭受理時だけ、第2ヘッダーを bad magic、bad version、bad reserved、cap超過の declared length、cap内の宣言長による truncated payload-or-crc に分ける。後者5件は production の wire 検査順に沿った排他的な決定木である。bad version 以降で前段 field に正常値を書き込むのは class の必要条件を明示するだけで、宣言長、後続 byte、payload、先頭 CRC 構成は任意に残す。

production seam、wire 検査順、oracle、unwinding assertion は変更していない。`journal.rs` は変更せず、baseline/post-revert SHA256 は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC` である。

## 実行環境と判定

正規入口は Windows x64 から WSL2 Ubuntu x86_64 の `KANI_PACKAGE=synvelis-gateway KANI_JOBS=1 KANI_HARNESS=<filter> mise run test-formal-kani`。各 CBMC process に外側300秒を適用する。Pass は failed checks が0、`VERIFICATION:- SUCCESSFUL`、Kani Verification Time が300秒以内の子だけである。wall は compile/loading を含む。1回ずつの測定であり、性能改善または退行の因果とは記録しない。

parent proof の code target は `48f9c8968c1ddc2e3c3150a7ec53a414323b30bd`、回帰と mutation/post-revert の target は `8315dcaabe765b5361f691113ce2fde7f3a9886b` である。後者は docs/evidence だけを追加した descendant で、formal harness hash は両 target で `DEC8F10BE3D31E20A942848D1071A3CA690A5DD1BF1E5FDC4C91E6B5666D5192` と一致する。production seam、outcome helper、wire 検査順、oracle は変わっていない。各 invocation の SHA/hash は [proof ledger](formal-proof-runs.jsonl) に記録する。

parent2件と回帰 lane は並行して実行した。wall と RSS は lane ごとの実測だが、並行実行の単純和や比較から性能因果を主張しない。RSS は約1秒間隔で採取した process tree の値で、正確な peak ではない。CBMC の外側 timeout、OOM、unwinding failure、内部停滞は観測されなかった。

## 新規 shard の実測

| 対象 | verdict / exit | 成功数 | VT 最大 (秒) | VT 合計 (秒) | wall (秒) |
| --- | --- | ---: | ---: | ---: | ---: |
| [P01/T17](slice22-p01-t17.log.gz) | Pass / 0 | 7 / 7 | 99.533 | 552.809 | 645.538 |
| [P02/T18](slice22-p02-t18.log.gz) | Pass / 0 | 7 / 7 | 145.646 | 854.998 | 968.775 |

子14件はすべて300秒以内に Pass した。VT 合計は1407.807秒、2 invocation の wall 合計は1614.314秒である。wall 合計は並行実行された2 invocation の単純和であり、実 elapsed ではない。親行は coverage に二重計上しない。この結果が示すのは、同じ header-only terminal helper を別 `(P,T)` parent へ coverage-preserving に適用でき、最大枝 cost を145.646秒に抑えられたことである。

## Kani 回帰

| 対象 | verdict / exit | 成功数 | VT 最大 (秒) | wall (秒) |
| --- | --- | ---: | ---: | ---: |
| [len00〜09](slice22-short00.log.gz) | Pass / 0 | 10 / 10 | 0.605 | 79.643 |
| [len10〜19](slice22-short10.log.gz) | Pass / 0 | 10 / 10 | 29.613 | 191.145 |
| [先頭ヘッダー拒否](slice22-bad-header.log.gz) | Pass / 0 | 1 / 1 | 12.321 | 60.269 |
| [先頭フレーム不足](slice22-incomplete.log.gz) | Pass / 0 | 1 / 1 | 11.634 | 58.239 |
| [既存 class](slice22-class.log.gz) | Pass / 0 | 8 / 8 | 177.465 | 1212.602 |
| [K-GJ-02](slice22-kgj02.log.gz) | Pass / 0 | 1 / 1 | 36.573 | 85.466 |
| [K-GJ-03](slice22-kgj03.log.gz) | Pass / 0 | 1 / 1 | 27.803 | 75.885 |
| [slice 20 代表 P20/T04 first BadChecksum](slice22-slice20-short.log.gz) | Pass / 0 | 1 / 1 | 47.845 | 100.400 |
| [slice 20 代表 P00/T21/Q00 second BadChecksum](slice22-slice20-second.log.gz) | Pass / 0 | 1 / 1 | 58.138 | 110.098 |
| [slice 21 代表 P00/T16 accepted DeclaredLength](slice22-slice21-terminal.log.gz) | Pass / 0 | 1 / 1 | 45.781 | 94.971 |

既存 class の VT 最大は177.465秒だった。slice 21 の191.799秒より小さいが、並行 lane、harness 追加による binary 差、cache 状態を分けていないため性能改善の因果とは記録しない。いずれも300秒以内の Pass である。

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

[Windows 実走ログ](slice22-native.log.gz) と [prek 実走ログ](slice22-prek.txt)。GUI-L2 と EXT-L3 は NotApplicable。ローカル検証は変更範囲の証拠であり、統合検証は merge 後の対象 SHA の CI 証拠で判定する。

## Mutation と復元

cap 超過の宣言長を `BadLength` ではなく `TornTail` へ誤分類する変異を使った。[変異差分](slice22-length-classification-mutation.diff)。

| lane | 変異時 | 復元後 |
| --- | --- | --- |
| Windows `mise run test-formal` | Fail / exit 101。`header_without_crc_terminal_classification_branches` が期待 `BadLength` に対し `TornTail` を観測 | Pass / exit 0。gateway 63件、recording 16件 |
| WSL2 `outcomes::p01_t17::accepted_declared_length` | Fail / exit 1、1/734 failed、VT 68.239秒、wall 124.080秒 | Pass / exit 0、0/734 failed、VT 85.387秒、wall 134.139秒 |

変異時の `journal.rs` SHA256 は `C272A4B2288F0CF1B9B53DF192AAC0809DB26743607B872A91BD332C94F18C08`、復元後は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC` で、`git diff --quiet` は exit 0だった。[native 実走](slice22-mutation-native.log.gz)、[Kani 変異時](slice22-mutant-p01-declared-length.log.gz)、[Kani 復元後](slice22-postrevert-p01-declared-length.log.gz)、[mutation ledger](mutation-runs.jsonl) を参照する。

## Cost と計測上の注意

新規 parent2件、回帰10件、mutation/post-revert2件の canonical Kani invocation 合計は14件で、shell wall の単純和は3941.250秒、Kani Verification Time の合計は2990.721秒だった。これらは compile/loading と mutation 実験を含み、並行 lane の単純和である。採取された process tree RSS の最大は P01/T17 で4,528,892 KiB、P02/T18 で5,680,224 KiB、既存 class で8,915,708 KiBだった。約1秒間隔の sample であり正確な peak ではない。timeout、OOM、unwinding failure、内部停滞は観測されなかったが、この1回の計測から今後の完走を保証しない。

## 残件

全域 K-GJ-01 はまだ Required / NotRun であり、#659 は close しない。残る358件の固定長 parent、他の `(P,T)` header-only parent、第2ヘッダー拒否、第2フレーム不足、44 byte超、cap 近傍、allocation failure、file/FS/recovery、Authorization はこの保証に含めない。docs index は Coordinator が統合時に整備する。

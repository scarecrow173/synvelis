# Slice 23 gateway replay の short-tail parent 一般化

K-GJ-01 全域は **Required / NotRun**。slice 22 の433行のうち Required / NotRun だった `trailing::p00::t00`、`trailing::p05::t07`、`trailing::p09::t15` の3行を外し、各3件の子へ置き換えた。430行と [置換する9行](slice23-matrix.tsv) を合わせた439行で0〜44 byteの入力領域を覆う。親3行は実行状態として Required / NotRun のまま扱い、diagnostic parent run は集計しない。[coverage audit](slice23-coverage-audit.json) は行数、親行の状態、filter の一意性、分割形状、子9件の実走完結を確認した。全域 Sync Commit は更新しない。

行数 accounting では、slice 22 の75 Pass・358 Required / NotRunから親3行の Required / NotRunを外し、子9行の Passを加える。したがって84 Pass・355 Required / NotRun、合計439行である。残り355件は coverage 集計上 Required / NotRun であり、実行済みと読み替えない。

## 対象選定と分割した仕組み

[target audit](slice23-target-audit.json) は、`T < 16` の未分解 parent から `P00/T00`（n=20）、`P05/T07`（n=32）、`P09/T15`（n=44）を選んだ根拠を記録する。`T=0` の最小入力、中間の `T=7`、`T=16` の直前かつ最大入力長の `T=15` なので、末尾長と入力長の両方で下端・中間・境界を代表する。3件とも slice 22 後の coverage 上 Required / NotRun であり、既存 child filter との重複はない。

slice 20 の short-tail helper は変更せず、既存 macro invocation を3件追加した。`T < 16` では先頭フレーム受理後の残り byte はヘッダー未満なので、第2ヘッダーの解釈へ進まない。受理枝の停止理由は `T=0` なら `CleanEnd`、`1 <= T <= 15` なら `TornTail` である。先頭拒否では残り byte を読まない。

各 parent を先頭フレームの CRC 不一致、seq 不一致、受理の3件に分けた。完全な先頭フレームについて、格納 checksum `S`、独立 CRC `C`、wire seq `s` とすると、`S != C`、`S = C ∧ s != 0`、`S = C ∧ s = 0` は排他的かつ網羅的である。CRC 不一致は非零差分 `d` による `S = C xor d` で構成し、payload と残り byte は任意に残す。seq 不一致と受理では正しい CRC を書き込むので、CRC 不一致との重なりを除外している。

production seam、wire 検査順、oracle、unwinding assertion は変更していない。`journal.rs` は変更せず、baseline/post-revert SHA256 は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC` である。

## 実行環境と判定

正規入口は Windows x64 から WSL2 Ubuntu x86_64 の `KANI_PACKAGE=synvelis-gateway KANI_JOBS=1 KANI_HARNESS=<filter> mise run test-formal-kani`。Kani は0.68.0、CBMC は6.11.0で、各 CBMC process に外側300秒を適用する。Pass は failed checks が0、`VERIFICATION:- SUCCESSFUL`、Kani Verification Time が300秒以内の子だけである。wall は compile/loading を含む。1回ずつの測定であり、性能改善または退行の因果とは記録しない。

parent proof の code target は `7d8a943eb53f15bb7d09337ea85f6a8bbb805f7c`、回帰の target は `be8938e6188b9af0217f258e56a1c466519d5dcf`、mutation/post-revert の target は `58b722cacb32ed8db532675b0fe1fdaac19ce64d` である。後者2件は docs/evidence だけを追加した descendant で、formal harness hash は各 target で `DEC8F10BE3D31E20A942848D1071A3CA690A5DD1BF1E5FDC4C91E6B5666D5192` と一致する。production seam、outcome helper、wire 検査順、oracle は変わっていない。各 invocation の SHA/hash は [proof ledger](formal-proof-runs.jsonl) に記録する。

parent3件と回帰 lane は並行して実行した。wall と RSS は lane ごとの実測だが、並行実行の単純和や比較から性能因果を主張しない。RSS は約1秒間隔で採取した process tree の値で、正確な peak ではない。通常 lane で CBMC の外側 timeout、OOM、unwinding failure、内部停滞は観測されなかった。

## 新規 shard の実測

| 対象 | verdict / exit | 成功数 | VT 最大 (秒) | VT 合計 (秒) | wall (秒) |
| --- | --- | ---: | ---: | ---: | ---: |
| [P00/T00](slice23-p00-t00.log.gz) | Pass / 0 | 3 / 3 | 28.763 | 81.765 | 202.133 |
| [P05/T07](slice23-p05-t07.log.gz) | Pass / 0 | 3 / 3 | 78.964 | 143.104 | 267.484 |
| [P09/T15](slice23-p09-t15.log.gz) | Pass / 0 | 3 / 3 | 93.767 | 167.562 | 293.651 |

子9件はすべて300秒以内に Pass した。VT 合計は392.432秒、3 invocation の wall 合計は763.267秒である。wall 合計は並行実行された invocation の単純和であり、実 elapsed ではない。親行は coverage に二重計上しない。この結果が示すのは、同じ short-tail helper を別 `(P,T)` parent へ coverage-preserving に適用でき、最大枝 cost を93.767秒に抑えられたことである。

## Kani 回帰

| 対象 | verdict / exit | 成功数 | VT 最大 (秒) | wall (秒) |
| --- | --- | ---: | ---: | ---: |
| [len00〜09](slice23-short00.log.gz) | Pass / 0 | 10 / 10 | 3.058 | 113.771 |
| [len10〜19](slice23-short10.log.gz) | Pass / 0 | 10 / 10 | 29.032 | 186.962 |
| [先頭ヘッダー拒否](slice23-bad-header.log.gz) | Pass / 0 | 1 / 1 | 11.309 | 59.151 |
| [先頭フレーム不足](slice23-incomplete.log.gz) | Pass / 0 | 1 / 1 | 11.439 | 58.134 |
| [既存 class](slice23-class.log.gz) | Pass / 0 | 8 / 8 | 199.191 | 1236.830 |
| [K-GJ-02](slice23-kgj02.log.gz) | Pass / 0 | 1 / 1 | 37.512 | 88.292 |
| [K-GJ-03](slice23-kgj03.log.gz) | Pass / 0 | 1 / 1 | 26.875 | 76.788 |
| [slice 20 代表 P20/T04 first BadChecksum](slice23-slice20-short.log.gz) | Pass / 0 | 1 / 1 | 46.467 | 98.603 |
| [slice 21 代表 P00/T16 accepted DeclaredLength](slice23-slice21-terminal.log.gz) | Pass / 0 | 1 / 1 | 47.166 | 97.286 |
| [slice 22 代表 P01/T17 accepted BadVersion](slice23-slice22-terminal.log.gz) | Pass / 0 | 1 / 1 | 82.522 | 136.305 |

既存 class の VT 最大は199.191秒だった。slice 22 の177.465秒より大きいが、並行 lane、harness 追加による binary 差、cache 状態を分けていないため性能退行の因果とは記録しない。いずれも300秒以内の Pass である。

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

[Windows 実走ログ](slice23-native.log.gz) と [prek 実走ログ](slice23-prek.txt)。GUI-L2 と EXT-L3 は NotApplicable。ローカル検証は変更範囲の証拠であり、統合検証は merge 後の対象 SHA の CI 証拠で判定する。

## Mutation と復元

ヘッダー未満の terminal trailing bytes を `TornTail` ではなく `BadMagic` へ誤分類する変異を使った。[変異差分](slice23-short-tail-mutation.diff)。

| lane | 変異時 | 復元後 |
| --- | --- | --- |
| Windows `mise run test-formal` | Fail / exit 101。`minimum_frames_leave_a_terminal_classification_attempt` を含む4件の終端分類テストが失敗 | Pass / exit 0。gateway 63件、recording 16件 |
| WSL2 `outcomes::p05_t07::first_accepted` | Fail / exit 1、1/689 failed、assertion `out.stop == stop`、VT 37.870秒、wall 90.215秒 | Pass / exit 0、0/689 failed、VT 62.083秒、wall 108.401秒 |

変異時の `journal.rs` SHA256 は `81B839FFEA45B8C00D4427E6DC24CCF2744E9797D977045D56458E235CA021EC`、復元後は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC` で、`git diff --quiet` は exit 0だった。[native 実走](slice23-mutation-native.log.gz)、[Kani 変異時](slice23-mutant-p05-t07-first-accepted.log.gz)、[Kani 復元後](slice23-postrevert-p05-t07-first-accepted.log.gz)、[mutation ledger](mutation-runs.jsonl) を参照する。

## Cost と計測上の注意

新規 parent3件、回帰10件、mutation/post-revert2件の canonical Kani invocation 合計は15件で、shell wall の単純和は3114.006秒、Kani Verification Time の合計は1956.459秒だった。これらは compile/loading と mutation 実験を含み、並行 lane の単純和である。採取された process tree RSS の最大は parent P09/T15 で3,639,920 KiB、既存 class で8,918,168 KiB、post-revert P05/T07 で3,213,476 KiBだった。CBMC process の採取最大は既存 class で5,484,952 KiBだった。約1秒間隔の sample であり正確な peak ではない。timeout、OOM、unwinding failure、内部停滞は観測されなかったが、この1回の計測から今後の完走を保証しない。

## 残件

全域 K-GJ-01 はまだ Required / NotRun であり、#659 は close しない。残る355件の固定長 parent、他の `(P,T)` short-tail parent、第2ヘッダー拒否、第2フレーム不足、44 byte超、cap 近傍、allocation failure、file/FS/recovery、Authorization はこの保証に含めない。docs index は Coordinator が統合時に整備する。

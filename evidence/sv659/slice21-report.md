# Slice 21 gateway replay の header-only terminal 分割

K-GJ-01 全域は **Required / NotRun**。slice 20 の409行のうち Required / NotRun だった `trailing::p00::t16` と `trailing::p04::t19` の2行を外し、各7件の子へ置き換えた。407行と [置換する14行](slice21-matrix.tsv) を合わせた421行で0〜44 byteの入力領域を覆う。親2行は実行状態として Required / NotRun のまま扱い、diagnostic parent run は集計しない。[coverage audit](slice21-coverage-audit.json) は行数、親行の状態、filter の一意性、分割形状を確認した。全域 Sync Commit は更新しない。

行数 accounting では、slice 20 の47 Pass・362 Required / NotRunから親2行の Required / NotRunを外し、子14行の Passを加える。したがって61 Pass・360 Required / NotRun、合計421行である。残り360件は coverage 集計上 Required / NotRun であり、実行済みと読み替えない。

## 分割した仕組み

`T = 16..=19` では、先頭フレーム受理後に第2ヘッダー16 byteを読めるが、payload 長0のフレームでも CRC field まで20 byte必要なので第2フレームは必ず収まらない。したがって terminal は第2 CRC/seq へ進まず、magic、version、reserved、宣言長、残量不足で決まる。

各 parent を次の7件に分けた。先頭フレームは CRC 不一致、seq 不一致、受理に分ける。先頭拒否の2件では後続 byte を読まないため第2ヘッダーは任意のままである。先頭受理時だけ、第2ヘッダーを bad magic、bad version、bad reserved、cap超過の declared length、cap内の宣言長による truncated payload-or-crc に分ける。後者5件は production の wire 検査順に沿った排他的な決定木である。bad version 以降で前段 field に正常値を書き込むのは class の必要条件を明示するだけで、宣言長、後続 byte、payload、先頭 CRC 構成は任意に残す。

production seam、wire 検査順、oracle、unwinding assertion は変更していない。`journal.rs` は変更せず、baseline/post-revert SHA256 は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC` である。

## 実行環境と判定

正規入口は Windows x64 から WSL2 Ubuntu x86_64 の `KANI_PACKAGE=synvelis-gateway KANI_JOBS=1 KANI_HARNESS=<filter> mise run test-formal-kani`。各 CBMC process に外側300秒を適用する。Pass は failed checks が0、`VERIFICATION:- SUCCESSFUL`、Kani Verification Time が300秒以内の子だけである。wall は compile/loading を含む。1回ずつの測定であり、性能改善または退行の因果とは記録しない。

parent proof の code target は `0503486fee81f6527ebf338d6a4c5bb744258faa`、多くの回帰は `7fb7012374c03227f0d25648c01085bbcc401a6c`、slice 20 代表の2件は `b2a960459ed815678ea3ea041851018935cc3799` である。その後の `b06b4a40e55440a6562d8ceaba76f37ffacd7ddd` は native test の clippy 指摘だけを修正し、production seam、outcome helper、wire 検査順、oracle を変えていない。post-revert child は `b06b4a40e55440a6562d8ceaba76f37ffacd7ddd` で Pass した。各 invocation の SHA/hash は [proof ledger](formal-proof-runs.jsonl) に記録する。

初期の process watcher は同一 worktree の複数 cargo-kani root をまとめて採取した。p00/p04 と一部回帰を並行したため、これらの RSS は lane 固有の上限として扱わない。watcher は harness 単位へ修正したが、修正前の artifact を欠損とはみなさず、性能因果の証拠には使わない。`kgj03` の process artifact は採取されなかったため memory を記録しない。CBMC の外側 timeout、OOM、unwinding failure、内部停滞は観測されなかった。

## 新規 shard の実測

| 対象 | verdict / exit | 成功数 | VT 最大 (秒) | VT 合計 (秒) | wall (秒) |
| --- | --- | ---: | ---: | ---: | ---: |
| [P00/T16](slice21-p00-t16.log.gz) | Pass / 0 | 7 / 7 | 51.535 | 337.775 | 423.341 |
| [P04/T19](slice21-p04-t19.log.gz) | Pass / 0 | 7 / 7 | 140.403 | 840.460 | 959.919 |

子14件はすべて300秒以内に Pass した。VT 合計は1178.235秒、2 invocation の wall 合計は1383.260秒である。wall 合計は並行実行された2 invocation の単純和であり、実 elapsed ではない。親行は coverage に二重計上しない。この結果が示すのは、header-only terminal の代表 parent を枝ごとに選択でき、最大枝 cost を140.403秒に抑えられることである。

## Kani 回帰

| 対象 | verdict / exit | 成功数 | VT 最大 (秒) | wall (秒) |
| --- | --- | ---: | ---: | ---: |
| [len00〜09](slice21-short00.log.gz) | Pass / 0 | 10 / 10 | 0.568 | 74.861 |
| [len10〜19](slice21-short10.log.gz) | Pass / 0 | 10 / 10 | 26.863 | 176.266 |
| [先頭ヘッダー拒否](slice21-bad-header.log.gz) | Pass / 0 | 1 / 1 | 11.615 | 58.930 |
| [先頭フレーム不足](slice21-incomplete.log.gz) | Pass / 0 | 1 / 1 | 11.929 | 59.557 |
| [既存 class](slice21-class.log.gz) | Pass / 0 | 8 / 8 | 191.799 | 1228.281 |
| [K-GJ-02](slice21-kgj02.log.gz) | Pass / 0 | 1 / 1 | 37.045 | 86.040 |
| [K-GJ-03](slice21-kgj03.log.gz) | Pass / 0 | 1 / 1 | 26.281 | 74.718 |
| [slice 20 代表 P20/T04 first BadChecksum](slice21-slice20-short.log.gz) | Pass / 0 | 1 / 1 | 44.082 | 92.479 |
| [slice 20 代表 P00/T21/Q00 second BadChecksum](slice21-slice20-second.log.gz) | Pass / 0 | 1 / 1 | 58.311 | 107.857 |

既存 class の VT 最大は slice 20 の161.827秒から191.799秒へ増えた。並行 lane、harness 追加による binary 差、cache 状態を分けていないため、性能退行の因果とは記録しない。いずれも300秒以内の Pass である。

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

[Windows 実走ログ](slice21-native.log.gz) と [prek 実走ログ](slice21-prek.txt)。GUI-L2 と EXT-L3 は NotApplicable。ローカル検証は変更範囲の証拠であり、統合検証は merge 後の対象 SHA の CI 証拠で判定する。

## Mutation と復元

cap 超過の宣言長を `BadLength` ではなく `TornTail` へ誤分類する変異を使った。[変異差分](slice21-length-classification-mutation.diff)。

| lane | 変異時 | 復元後 |
| --- | --- | --- |
| Windows `mise run test-formal` | Fail / exit 101。`header_without_crc_terminal_classification_branches` が期待 `BadLength` に対し `TornTail` を観測 | Pass / exit 0。gateway 63件、recording 16件 |
| WSL2 `outcomes::p00_t16::accepted_declared_length` | Fail / exit 1、1/733 failed、VT 33.638秒、wall 84.015秒 | Pass / exit 0、0/733 failed、VT 42.566秒、wall 86.281秒 |

変異時の `journal.rs` SHA256 は `C272A4B2288F0CF1B9B53DF192AAC0809DB26743607B872A91BD332C94F18C08`、復元後は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC` で、`git diff --quiet` は exit 0だった。[native 実走](slice21-mutation-native.log.gz)、[Kani 変異時](slice21-mutant-p00-declared-length.log.gz)、[Kani 復元後](slice21-postrevert-p00-declared-length.log.gz)、[mutation ledger](mutation-runs.jsonl) を参照する。

## 残件

全域 K-GJ-01 はまだ Required / NotRun であり、#659 は close しない。残る360件の固定長 parent、他の `(P,T)` header-only parent、第2ヘッダー拒否、第2フレーム不足、44 byte超、cap 近傍、allocation failure、file/FS/recovery、Authorization はこの保証に含めない。docs index は Coordinator が統合時に整備する。

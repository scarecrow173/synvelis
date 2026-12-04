# Slice 20 gateway replay の outcome 分割一般化

K-GJ-01 全域は **Required / NotRun**。slice 19 の403行のうち Required / NotRun だった2行を置換し、401行と [置換する8行](slice20-matrix.tsv) を合わせた409行で0〜44 byteの入力領域を覆う。親2行は実行状態として Required / NotRun のまま扱い、diagnostic parent run は集計せず、行数上は子8行へ置換する。[coverage audit](slice20-coverage-audit.json) は行数、親行の状態、filter の一意性、分割形状を確認した。全域 Sync Commit は更新しない。

## 一般化した仕組み

完全フレームの CRC 不一致、seq 不一致、受理を `constrain_complete_frame` で構成する。CRC 不一致は独立 CRC `C` と任意の非零32 bit値 `d` による `C xor d` で表し、`d = S xor C` の逆算があるため任意の格納値 `S != C` を失わない。seq 不一致は任意の `seq != expected`、受理は正確な seq と CRC を使う。payload byte はすべて任意である。

固定末尾が16 byte未満の parent は `check_short_tail` と `short_tail_outcomes!` に、第2フレームが収まる parent は `check_second_complete_*` と `second_complete_outcomes!` に分けた。macro は harness 名と `(P,T,Q)` の compile-time 形状検査だけを生成し、判定ロジックを複製しない。第2フレームの記号化は `SECOND_END` までの厳密な範囲に限定する。production seam、wire 検査順、oracle、unwinding assertion は変更していない。

最初の `P00/T21/Q00` 第2フレーム実行は、後続1 byteまでを第2フレームへ含めた harness 側の構成誤りで3件とも stop assertion に反例を返した。production の反例ではないため coverage に入れず、境界を修正した commit `99d44de264d1ad8dbf57acb39c558ae86a4852f1` で再実行した。修正前後の両方の artifact を残し、Pass 集計には修正後だけを使う。

この helper は受理後の終端分類が固定 `(P,T,Q)` から一意に定まる parent にだけ適用する。`T = 16..=19`、第2ヘッダー拒否、第2フレーム不足は terminal classification が第2ヘッダーや宣言長に依存するため対象外である。これらを同じ helper に入れると条件を落とすので、次の分解では terminal 種別ごとの helper に分ける。

## 実行環境と判定

正規入口は Windows x64 から WSL2 Ubuntu x86_64 の `KANI_PACKAGE=synvelis-gateway KANI_JOBS=1 KANI_HARNESS=<filter> mise run test-formal-kani`。各 CBMC process に外側300秒を適用する。Pass は failed checks が0、`VERIFICATION:- SUCCESSFUL`、Kani Verification Time が300秒以内の子だけである。wall は compile/loading を含み、RSS は約1秒間隔の process tree 採取値で正確な peak ではない。最終確認の一部と回帰は2 lane を並行したため、wall と RSS は lane 固有の上限として扱わず、時間資源の比較には使わない。[実行環境](slice20-environment.txt) と [proof ledger](formal-proof-runs.jsonl) を参照する。

証拠の最終 code target は `99d44de264d1ad8dbf57acb39c558ae86a4852f1` である。最初の `P20/T04` と先頭拒否2件は commit 前または修正前 SHA で観測したが、coverage 集計には使わず、最終 SHA で再実行した。`journal.rs` は変更せず、SHA256 は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC` である。

## 新規 shard の実測

| 対象 | verdict / exit | 成功数 | VT 最大 (秒) | VT 合計 (秒) | wall (秒) | CBMC / tree RSS 最大 (MiB) |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| [P20/T04 final](slice20-p20-t04-final.log.gz) | Pass / 0 | 3 / 3 | 110.977 | 190.558 | 247.162 | 2583.3 / 5027.2 |
| [P00/T21/Q00 first BadChecksum final](slice20-p00-t21-q00-first-bad-checksum-final.log.gz) | Pass / 0 | 1 / 1 | 27.833 | 27.833 | 70.031 | 1759.0 / 2717.3 |
| [P00/T21/Q00 first SequenceGap final](slice20-p00-t21-q00-first-sequence-gap-final.log.gz) | Pass / 0 | 1 / 1 | 28.114 | 28.114 | 75.217 | 2583.3 / 4832.6 |
| [P00/T21/Q00 second fixed](slice20-p00-t21-q00-second-fixed.log.gz) | Pass / 0 | 3 / 3 | 76.921 | 206.965 | 261.243 | 1404.7 / 4495.7 |

子8件はすべて300秒以内に Pass した。VT 合計は453.470秒、4 invocation の wall 合計は653.653秒である。親の diagnostic run を slice 20 で新たに coverage へ入れていないため、総 solver cost の増減は示せない。この結果が示すのは、枝ごとの最大 cost を110.977秒に抑えたまま、短い末尾と完全第2フレームの代表を独立に選択できることである。1回ずつの測定であり、wall は compile/loading を含む。

行数 accounting は、slice 19 の403行から Required / NotRun の親2行を外した401行へ、Pass した子8行を加えた409行である。slice 19 時点の39 Passと、親2行を除いた362 Required / NotRunを引き継ぎ、slice 20 の8 Passを加えると47 Pass・362 Required / NotRunとなる。残り362件は coverage 集計上 Required / NotRun であり、実行済みと読み替えない。

## Kani 回帰

| 対象 | verdict / exit | 成功数 | VT 最大 (秒) | wall (秒) |
| --- | --- | ---: | ---: | ---: |
| [len00〜09](slice20-short00.log.gz) | Pass / 0 | 10 / 10 | 0.534 | 73.873 |
| [len10〜19](slice20-short10.log.gz) | Pass / 0 | 10 / 10 | 25.672 | 170.925 |
| [先頭ヘッダー拒否](slice20-bad-header.log.gz) | Pass / 0 | 1 / 1 | 11.196 | 56.765 |
| [先頭フレーム不足](slice20-incomplete.log.gz) | Pass / 0 | 1 / 1 | 10.936 | 56.686 |
| [既存 class](slice20-class.log.gz) | Pass / 0 | 8 / 8 | 161.827 | 1141.450 |
| [K-GJ-02](slice20-kgj02.log.gz) | Pass / 0 | 1 / 1 | 35.076 | 82.571 |
| [K-GJ-03](slice20-kgj03.log.gz) | Pass / 0 | 1 / 1 | 25.751 | 72.685 |
| [slice 19 代表 P24/T00 first BadChecksum](slice20-slice19-short.log.gz) | Pass / 0 | 1 / 1 | 48.543 | 96.982 |
| [slice 19 代表 P01/T23/Q03 second BadChecksum](slice20-slice19-second.log.gz) | Pass / 0 | 1 / 1 | 86.520 | 137.999 |

既存 class の VT 最大は slice 19 の136.998秒から161.827秒へ増えた。並行 lane、harness 追加による binary 差、cache 状態を分けていないため、性能退行または改善の因果とは記録しない。いずれも300秒以内の Pass である。

## Windows OS-L1

| コマンド | exit | 結果 |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | NotRun。Windows OS error 206 |
| `mise exec -- cargo fmt -p synvelis-gateway -- --check` | 0 | Pass。整形の package 補助証拠 |
| `mise run check synvelis-gateway` | 0 | Pass |
| `mise run lint synvelis-gateway` | 0 | Pass |
| `mise run test synvelis-gateway` | 0 | Pass |
| `mise run test-formal` | 0 | Pass。gateway 62件、recording 16件 |
| `mise exec -- prek run --files …` | 0 | Pass。コミット時フックと最終確認 |

[Windows 実走ログ](slice20-native.log.gz) と [prek 実走ログ](slice20-prek.txt)。GUI-L2 と EXT-L3 は NotApplicable。ローカル検証は変更範囲の証拠であり、統合検証は merge 後の対象 SHA の CI 証拠で判定する。

## Mutation と復元

先頭フレームで CRC と seq の両方が不一致になり得る領域を検査するため、一時的に seq 検査を CRC 検査の前へ移した。[変異差分](slice20-crc-priority-mutation.diff)。

| lane | 変異時 | 復元後 |
| --- | --- | --- |
| Windows `mise run test-formal` | Fail / exit 101。期待 `BadChecksum` に対し `SequenceGap` を観測 | Pass / exit 0 |
| WSL2 `outcomes::p00_t21_q00::first_bad_checksum` | Fail / exit 1、VT 24.183秒、wall 73.655秒。停止理由の assertion が失敗 | Pass / exit 0、VT 26.221秒、wall 69.229秒 |

変異時の `journal.rs` SHA256 は `CD0149C9F0BAB72A36790F1A88C42F547889AE2B7CE16EE63C69A1E8A49CBEDA`、復元後は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC` で、`git diff --quiet` は exit 0だった。[native 実走](slice20-mutation-native.log.gz)、[Kani 変異時](slice20-mutant-p00-first-crc.log.gz)、[Kani 復元後](slice20-postrevert-p00-first-crc.log.gz)、[mutation ledger](mutation-runs.jsonl) を参照する。

## 残件

全域 K-GJ-01 はまだ Required / NotRun であり、#659 は close しない。残る362件の固定長 parent、terminal 種別が第2ヘッダー条件へ依存する領域、44 byte超、cap 近傍、allocation failure、file/FS/recovery、Authorization はこの保証に含めない。docs index は Coordinator が統合時に整備する。

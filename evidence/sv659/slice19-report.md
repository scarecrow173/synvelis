# Slice 19 gateway replay の結果分割

K-GJ-01 全域は **Required / NotRun**。slice 18 の397行のうち Required / NotRun だった2行を置換する。ほかの395行は [slice 18 matrix](slice18-matrix.tsv) を参照する。新しい全域は395行と [置換する8行](slice19-matrix.tsv) を合わせた403行である。新規8件と、slice 18 の対象 SHA で完走した31件に実走証跡がある。残る364件は Required / NotRun。元の2行を選ぶ diagnostic filter は集計から外す。

## 分割の根拠

| 元の形状 | 選定理由 | 子 |
| --- | --- | --- |
| `P24/T00` | 44 byte で先頭 payload が最大。先頭 CRC は38 byteを処理し、受理時は24 byteを所有化し、同じ prefix を再 replay する | 先頭の CRC 不一致、seq 不一致、受理 |
| `P01/T23/Q03` | 44 byte に第2フレームまで収まる。2回の CRC、最大2 record の所有化、3通りの prefix を選び得る | 先頭の CRC 不一致、seq 不一致、先頭受理かつ第2の CRC 不一致、seq 不一致、受理 |

完全フレームの CRC 不一致領域は、独立 CRC `C` に任意の非零32 bit値 `d` を xor して格納する。任意の `S != C` に対し `d = S xor C` が一意に決まる。この領域の seq は任意のため、CRC と seq の同時不一致を含む。残る `S = C` の領域は期待 seq との一致と不一致に分かれる。期待 seq は先頭で0、第2で1。各領域で payload の全 byte を任意にする。各不一致に `d=1` または `seq=expected+1` を選べるため、親の任意の payload に対し3通りを構成できる。

第2フレームは先頭の受理領域だけを3分割する。先頭拒否の子では、親が指定した第2ヘッダーと長さを保ち、第2 seq・CRC・payload を任意にする。この区分により、第2フレームの意味上の結果が違う同じ入力を複数の子に数えず、先頭拒否の入力を失わない。matrix の親2行の元の状態、8 filter の定義、先頭／第2の分類の各組み合わせに属する行がちょうど1行であることを照合した。

本番 `replay` の期待停止理由、prefix、受理数、payload、および従来の全契約を共有 oracle で検査する。prefix は各子で既知の境界を期待値として assert し、その prefix を本番へ再入力して CleanEnd と全 record 同一性を検査する。unwinding assertions は有効。入力の固定に使う CRC は独立 oracle の計算値である。

## 実行環境と判定

正規入口は Windows x64 から WSL2 Ubuntu x86_64 の `KANI_PACKAGE=synvelis-gateway KANI_JOBS=1 KANI_HARNESS=<filter> mise run test-formal-kani`。各 CBMC process に外側300秒を適用する。Pass は failed checks が0、`VERIFICATION:- SUCCESSFUL`、Kani の Verification Time が300秒以内の子だけ。外側停止は timeout event、unwinding failure は unwind assertion の失敗、OOM は明示的なメモリ枯渇の記録で識別する。terse 出力で内部段階が分からない場合は Symex、Solver、内部停滞を断定しない。wall は compile/loading を含む。RSS はおよそ1秒間隔のサンプルで、tree RSS は各 process の採取値の和である。

コード対象は `9a4fecb4f311a9820212ffd65c96a43c511637c8`。[実行環境](slice19-environment.txt) と [proof ledger](formal-proof-runs.jsonl)。対象 SHA は各実行のソースと証跡を特定する値である。全域 Sync Commit は未更新。保証は 0〜44 byte 内の選択領域に限る。

### 新規 shard の実測

| 対象 | verdict / exit | 成功数 | VT 最大 (秒) | wall (秒) | CBMC / tree RSS (MiB) |
| --- | --- | ---: | ---: | ---: | ---: |
| [P01/T23/Q03](slice19-p01-t23-q03.log.gz) | Pass / 0 | 5 / 5 | 108.395 | 465.277 | 2333.9 / 5529.4 |
| [P24/T00](slice19-p24-t00.log.gz) | Pass / 0 | 3 / 3 | 126.328 | 281.040 | 2801.4 / 4981.9 |

P01/T23/Q03 で先頭から拒否する2件の VT は28.569〜31.498秒。第2まで進む3件は80.906〜108.395秒。P24/T00 で先頭から拒否する2件は44.271〜46.804秒。受理する子は126.328秒。各子の VT は [matrix](slice19-matrix.tsv) に記録した。新規8件をすべて実行した2 invocation の wall 合計は746.317秒。

残る364件は slice 18 の固定 filter を選択する。再実行で予算を超えた形状には、収まる先頭フレームと第2フレームに同じ三分割を適用できる。子でも超える場合は、CRC 不一致を xor 差分の上位 bit で、seq 不一致を期待 seq と初めて異なる最上位 byte の位置で、受理を payload の byte 値域でそれぞれ分割できる。CPU が増加して外側停止した場合、Symex と Solver の段階別計測が律速の切り分けに必要である。

## Windows OS-L1

| コマンド | exit | 結果 |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | NotRun。Windows OS error 206 |
| `mise exec -- cargo fmt -p synvelis-gateway -- --check` | 0 | Pass。整形の package 補助証拠 |
| `mise run check synvelis-gateway` | 0 | Pass |
| `mise run lint synvelis-gateway` | 0 | Pass |
| `mise run test synvelis-gateway` | 0 | Pass |
| `mise run test-formal` | 0 | Pass。gateway 62件、recording 16件 |

[Windows 実走ログ](slice19-native.log.gz)。GUI-L2 と EXT-L3 は NotApplicable。マージ後の対象 SHA の CI 結果で統合検証を判定する。

## Mutation と復元

先頭フレームの両方の検査が失敗する入力で優先順位を逆転させるため、一時的に seq 検査を CRC 検査の直前に移した。[変異差分](slice19-crc-priority-mutation.diff)。

| lane | 変異時 | 復元後 |
| --- | --- | --- |
| Windows `mise run test-formal` | Fail / exit 101。期待 `BadChecksum` に対し `SequenceGap` を観測 | Pass / exit 0 |
| WSL2 `outcomes::p01_t23_q03::first_bad_checksum` | Fail / exit 1、VT 26.538秒、wall 76.679秒。停止理由の assertion が失敗 | Pass / exit 0、VT 29.009秒、wall 72.831秒 |

変異前後の復元済み `journal.rs` の SHA256 はいずれも `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC`。復元後の source diff は exit 0。対象 SHA と変異時の digest は [mutation ledger](mutation-runs.jsonl) に記録した。[native 実走](slice19-mutation-native.log.gz)、[Kani 変異時](slice19-mutant-p01-first-crc.log.gz)、[Kani 復元後](slice19-postrevert-p01-first-crc.log.gz)。

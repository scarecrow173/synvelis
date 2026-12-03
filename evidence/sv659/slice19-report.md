# Slice 19 gateway replay の結果分割

K-GJ-01 全域は **Required / NotRun**。slice 18 の397行のうち Required / NotRun だった2行を置換する。ほかの395行は [slice 18 matrix](slice18-matrix.tsv) を参照する。新しい全域は395行と [置換する8行](slice19-matrix.tsv) を合わせた403行である。元の2行を選ぶ diagnostic filter は集計から外す。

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

P01/T23/Q03 で先頭から拒否する2件の VT は28.569〜31.498秒。第2まで進む3件は80.906〜108.395秒。各子の VT は [matrix](slice19-matrix.tsv) に記録した。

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

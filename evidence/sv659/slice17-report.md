# slice 17 gateway replay decomposition

K-GJ-01 は **Required / NotRun**。最終 code head `9c68ef077ef9f01beb81c388f64781b09b5bae37` の 旧 len00..19 は **20/20**、拒否 shard は **2/2**、完全な先頭フレームの payload 長別 shard は **0/25** が Pass。
固定 len43/P23 は Pass。既存 class は 8/8 が Pass。K-GJ-02 は Pass、K-GJ-03 は Pass。
固定 len43/P23 と既存 class は、可変末尾を含む広い shard の完走数に含めない。

入力分割の定義と各 shard の実走結果は [matrix](slice17-matrix.json)、commit と source hash は [proof ledger](formal-proof-runs.jsonl) と [環境記録](slice17-environment.txt) に保存する。

### Canonical Kani 実走

Windows x64 から WSL2 Ubuntu x86_64、Kani 0.68.0 / CBMC 6.11.0 で、`KANI_PACKAGE=synvelis-gateway` と `KANI_JOBS=1` を設定して `mise run test-formal-kani` を実行した。filter は matrix に記録した。

| 実行ログ | verdict / mise exit | 完走 Pass / 観測 harness 数 | 最大 VT (s) | runner / shell (s) | CBMC / tree RSS (MiB) |
| --- | --- | --- | --- | --- | --- |
| [final-exact43-p23](slice17-final-exact43-p23.txt) | Pass / 0 | 1 / 1 | 74.262 | 257.313 / 262.849 | 2448.1 / 4224.0 |
| [final-header](slice17-final-header.txt) | Pass / 0 | 1 / 1 | 36.994 | 127.579 / 129.744 | 747.5 / 759.1 |
| [final-incomplete](slice17-final-incomplete.txt) | Pass / 0 | 1 / 1 | 53.373 | 365.497 / 373.815 | 682.6 / 727.9 |
| [final-mutant-payload00](slice17-final-mutant-payload00.txt) | Fail / 1 | 0 / 1 | — | 114.523 / 115.995 | 1963.5 / 3455.5 |
| [final-payload-matrix](slice17-final-payload-matrix.txt) | NotRun / 1 | 0 / 1 | — | 376.459 / 377.993 | 4626.3 / 4639.2 |
| [final-postrevert-payload00](slice17-final-postrevert-payload00.txt) | Pass / 0 | 1 / 1 | 76.118 | 125.978 / 127.551 | 2154.7 / 3394.3 |
| [final-regression-classes](slice17-final-regression-classes.txt) | Pass / 0 | 8 / 8 | 167.881 | 1250.583 / 1251.887 | 5358.0 / 8635.9 |
| [final-regression-kgj02](slice17-final-regression-kgj02.txt) | Pass / 0 | 1 / 1 | 37.412 | 83.761 / 85.070 | 1113.2 / 1938.9 |
| [final-regression-kgj03](slice17-final-regression-kgj03.txt) | Pass / 0 | 1 / 1 | 27.347 | 77.522 / 78.837 | 974.1 / 1429.7 |
| [final-regression-short-00](slice17-final-regression-short-00.txt) | Pass / 0 | 10 / 10 | 0.501 | 66.634 / 68.287 | 46.0 / 943.6 |
| [final-regression-short-10](slice17-final-regression-short-10.txt) | Pass / 0 | 10 / 10 | 29.123 | 174.972 / 176.372 | 1198.9 / 1211.5 |
| [mutant-payload00](slice17-mutant-payload00.txt) | Fail / 1 | 0 / 1 | — | 236.474 / 237.892 | 5665.7 / 6197.6 |
| [partition-exact43-p23](slice17-partition-exact43-p23.txt) | NotRun / 1 | 0 / 1 | — | 364.998 / 366.897 | 8473.4 / 8628.3 |
| [partition-header](slice17-partition-header.txt) | Pass / 0 | 1 / 1 | 12.618 | 45.144 / 46.446 | 846.8 / 858.6 |
| [partition-incomplete](slice17-partition-incomplete.txt) | Pass / 0 | 1 / 1 | 12.520 | 44.701 / 46.098 | 785.6 / 797.3 |
| [partition-p09](slice17-partition-p09.txt) | NotRun / 1 | 0 / 1 | — | 348.344 / 349.684 | 4690.8 / 4704.0 |
| [postrevert-payload00](slice17-postrevert-payload00.txt) | Pass / 0 | 1 / 1 | 276.057 | 331.525 / 332.877 | 5689.2 / 6408.0 |
| [probe-borrowed-len20](slice17-probe-borrowed-len20.txt) | NotRun / 1 | 0 / 1 | — | 400.102 / 401.709 | 8031.3 / 8043.9 |
| [probe-partition-header](slice17-probe-partition-header.txt) | NotRun / 1 | 0 / 1 | — | 364.135 / 365.508 | 5552.0 / 5564.9 |
| [probe-partition-incomplete](slice17-probe-partition-incomplete.txt) | Pass / 0 | 1 / 1 | 12.351 | 57.097 / 58.457 | 789.2 / 800.8 |
| [probe-partition-p00](slice17-probe-partition-p00.txt) | NotRun / 1 | 0 / 1 | — | 359.861 / 361.182 | 4697.6 / 4710.7 |
| [probe-partition-p09](slice17-probe-partition-p09.txt) | NotRun / 1 | 0 / 1 | — | 359.561 / 360.844 | 6283.8 / 6297.1 |
| [regression-classes](slice17-regression-classes.txt) | NotRun / 1 | 0 / 1 | — | 364.836 / 366.360 | 4459.8 / 4472.6 |
| [regression-kgj02](slice17-regression-kgj02.txt) | Pass / 0 | 1 / 1 | 59.732 | 107.722 / 109.001 | 2439.9 / 2825.9 |
| [regression-kgj03](slice17-regression-kgj03.txt) | Pass / 0 | 1 / 1 | 57.098 | 106.300 / 107.590 | 2281.2 / 2396.8 |
| [regression-short-00](slice17-regression-short-00.txt) | Pass / 0 | 10 / 10 | 0.520 | 68.349 / 69.779 | 43.8 / 948.9 |
| [regression-short-10](slice17-regression-short-10.txt) | Pass / 0 | 10 / 10 | 26.225 | 173.863 / 175.149 | 1366.5 / 1417.3 |

canonical Kani invocation の shell elapsed 合計は 6803.875 秒。compile/loading、未完走 probe、mutation/revert を含む。VT は Kani の Verification Time。CPU/RSS 採取ログは各 run と同名の `.process.jsonl.gz`。

### len43 の未完走要因

| 処理 | 観測結果と残る切り分け |
| --- | --- |
| 入力長・payload 長 | 旧 len43 は全 byte 任意のため先頭 payload の候補が 0〜23、2件目が収まる場合は両 payload の合計が最大3。今回の分割で長さ不正な先頭を切り出し、完全な先頭では P を固定した。可変末尾の影響を調べるため len43/P23 も別に測った。 |
| Parse loop | 44 byte 以下では受理最大2件と終端1回である。先頭で拒否する shard は低い unwind 上限と unwinding assertion で走査を検査した。固定 P09 は2件目のヘッダーも収まらないので、その未完走を複数 frame の受理だけで説明できない。 |
| CRC | 正常ヘッダーで完全な frame の CRC 入力は14〜38 byte。CRC field を任意に保つため、一致・不一致を含む。CRC 単体が支配的かは、今回のリプレイ全体の計測では確定していない。 |
| Allocation / copy | CRC と seq 通過後のみ payload を所有化する。payload00 でも records 自体の保持は発生する。借用 parser への切り出し後も任意 len20 が停止した。各 allocation の時間と実行時 allocator/OOM の保証は取得していない。 |
| Prefix 再 replay | 空 prefix、先頭フレーム終端、2件目の終端をすべて検査する。前回の初回 replay 単独の len44 も停止したため、再 replay の削除だけでは解決しない。 |

CBMC の外側予算は 1 process あたり 300 秒で、compile/loading を除く。canonical runner の terse output と1秒採取の CPU/RSS は、外側停止と反例・unwinding failure を区別できる。内部 Symex/Solver の割合や内部停滞は未特定で、OOM を確認した結果はない。RSS は process tree の採取値で、正確な peak / unique physical memory ではない。

同じ len43/P23 harness は借用解析版で外側停止し、元の production parser で VT 74.26243 秒で完走した。借用版の並列度と unwind は同じで、source hash と実行環境の採取値を matrix に記録した。単発計測のため、この差を CRC・allocation・CBMC 内部のいずれか単独に帰属させない。[借用版](slice17-partition-exact43-p23.txt)、[復元版](slice17-final-exact43-p23.txt)。

次の分割候補は `n` と `P` を固定した上で、残り0〜15 byte、16〜19 byte、20 byte 以上を分ける。20 byte 以上は第2ヘッダーの拒否、長さ不足、完全 frame の payload 長 0..=`4 - P` を覆う。必要なら本番の frame span 判定と CRC、所有化を別々に証明し、受理した span の縮約後も再 replay で同一の record を生成することを caller の接続条件として検証する。CRC/seq の正例へ限定する場合は対応する負例 shard が必要である。

可変末尾の P23 shard は `n=43` と `n=44` の2領域からなる。固定 `n=43` の Pass を起点に、次は `n=44`（末尾1 byte）を固定して、同じ CRC・seq・payload の領域を検証する。今回の一括実行は P23 の外側停止で終了し、後続24件には到達しなかった。

### Windows OS-L1

| コマンド | exit | 結果 |
| --- | --- | --- |
| `mise run fmt-check` | 1 | os error 206 により NotRun |
| `mise exec -- cargo fmt -p synvelis-gateway -- --check` | 0 | Pass。package fmt の補助証拠 |
| `mise run check synvelis-gateway` | 0 | Pass |
| `mise run lint synvelis-gateway` | 0 | Pass |
| `mise run test synvelis-gateway` | 0 | Pass |
| `mise run test-formal` | 0 | Pass |

[最終 OS-L1 実行ログ](slice17-final-native.txt)。借用解析版の [比較ログ](slice17-native.txt) も保存した。
`mise exec -- prek run --files …` はログの行末正規化後に exit 0。正規化後も27件の receipt と source hash を照合した。[prek ログ](slice17-prek.txt)。
GUI-L2/EXT-L3 はこの変更では NotApplicable。
ローカル検証は変更範囲の証拠で、統合検証は merge 後の対象 SHA の CI 証拠で判定する。

### Mutation / revert

CRC 不一致を `BadChecksum` から `SequenceGap` に変異させた。結果は **killed**。native mutant exit 101、Kani mutant Fail / exit 1。復元後の `test-formal` exit 0、payload00 proof Pass / exit 0。
復元前後の journal.rs SHA256 は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC`。
[変異差分](slice17-final-checksum-classification-mutation.diff)、[native 実行ログ](slice17-final-mutation-native.txt)、[比較結果](slice17-final-mutation.json)。

### Sync Commit と受入

main `ed1870dbb4d7968636fe8cf144f93b168c7a138a` を取り込んだ。取り込み差分は VCS-W06 の証跡2ファイルで、gateway の production/harness、依存定義と runner の同一性を確認した。[main 取り込み記録](slice17-main-sync.txt)。

K-GJ-01 全域の Sync Commit は未更新。局所 Pass は ledger の対象 SHA に紐づけた。
44 byte 超、cap 近傍の有効 payload、実行時 allocation failure、file/FS/recovery、Authorization、製品全体は保証範囲外。独立レビューは task の subagent 制約により NotRun。docs index は Coordinator が統合時に整備する。

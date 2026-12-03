# Slice 18 gateway replay の末尾長分割

K-GJ-01 全域は **Required / NotRun**。対象397件のうち 31 件が Pass。末尾長で分けた375件では 9 件が Pass。未完走と未選択の行ごとの扱いは [matrix](slice18-matrix.tsv) に記録する。固定 len43/P23 と len44/P23 の診断、および既存 class の結果はこの件数に含まない。

## 入力領域

| 領域 | 条件 | shard 数 |
| --- | --- | ---: |
| 短い入力 | `n = 0..=19` | 20 |
| 先頭ヘッダー拒否 | `20 <= n <= 44`、magic/version/reserved のいずれかが不正 | 1 |
| 先頭フレーム不足 | 同じ長さ域で先頭ヘッダー正常、`P > n-20`。cap 超過を含む | 1 |
| 第2ヘッダー未満 | 先頭フレームが収まり、固定した残量 `T = 0..=15` | 280 |
| 第2ヘッダーだけ収まる | 先頭フレームが収まり、固定した残量 `T = 16..=19` | 30 |
| 第2フレームの分類 | 先頭フレームが収まり、固定した残量 `T = 20..=24`。各形状をヘッダー拒否、長さ不足、収まる各 `Q` に分ける | 65 |

`P` と `Q` は、先頭と第2ヘッダーの宣言 payload 長である。先頭フレームが収まれば `0 <= P <= 24`、`T = n - 20 - P`、`0 <= T <= 24-P` が成立する。固定 `(P,T)` は325組あり、`T >= 20` の15組は第2ヘッダーの妥当性と `Q <= T-20` の真偽で排他的に65件になる。成立する `Q` の最大は `4-P`。対象域の各入力は397行のうち1行に属する。ソースの macro に列挙した375件の filter と `(P,T,Q)` をこの式から独立に列挙した行へ照合した。

不正ヘッダーは magic の1 byte を違えることで、長さ不足は許容残量を1 byte 上回る宣言値で実現できる。完全フレームでは正しい CRC field と seq を選べば受理に到達し、それぞれの field を変えると不一致経路に到達する。先頭や第2フレームの受理を事前条件に含めない。走査対象は本番の `replay`。テスト側は wire の定数と独立 CRC から stop、prefix、record 数と payload を検査する。従来の prefix 上限、CleanEnd の同値、0 起点 seq、prefix 再 replay の CleanEnd と全 record 同一性も検査し、unwinding assertions を有効に保つ。

## コストの切り分け

| 要因 | 観測と保証範囲 |
| --- | --- |
| 入力長と payload 長 | P23 の診断では len43 と len44 の双方で先頭 CRC 入力は37 byte、seq と checksum は任意。len44 は任意の末尾1 byte を加え、受理後の TornTail を検査する。可変長 P23 の外側停止と固定長2件の完走は、長さを固定する効果を調べる材料になる。 |
| Parse loop | T=0〜15 では先頭受理後に2件目のヘッダー取得が失敗する。T=16〜19 ではヘッダーと宣言長までは読めるが第2 CRC に進めない。T>=20 では第2 CRC、seq、payload copy に進み得る。受理は最大2件で、その後は終端分類が1回ある。 |
| CRC | wire の CRC 入力は先頭が `14+P` byte、第2が `14+Q` byte。P23 の新 shard は独立 CRC 照合も行うため、旧診断との VT 差は末尾長だけの測定値ではない。CRC 一致・不一致と、CRC 一致時の seq 不一致を各完全フレームで保持した。 |
| Allocation / copy | 本番は受理後に payload copy と record 保持を行う。固定 P23 の2診断では、同じ長さの1件を所有化し得る。短い末尾を処理する追加呼び出しに所有化はない。allocator 単体の時間と失敗時の挙動は計測対象外。 |
| Prefix 再 replay | 期待 prefix を assert し、その領域を本番へ再入力する。可能な prefix は 0、先頭末尾、第2末尾。slice16 の初回 replay 単独でも len44 は予算を超過した。 |
| Symex / Solver | 正規 runner の terse 出力は CBMC 全体の VT、監視は各 process の CPU tick と RSS を記録する。段階別の実行時間は観測できない。外側停止時は 300 秒の監視 event を用い、反例、unwinding failure、OOM、内部停滞とは区別する。 |

固定 P23 の診断では T00 が 69.697 秒、T01 が 77.713 秒で完走した。独立 CRC と payload を検査する新 shard では、同じ T00 と T01 がそれぞれ 128.513 秒、130.416 秒だった。固定入力での実行可能性を確認した。測定は各1回で、可変末尾 shard のコストを単一の処理には帰属できない。

未選択の行は固定 filter で個別実行する。固定長でも外側停止した場合の次候補は、先頭 CRC 不一致、CRC 一致かつ seq 不一致、受理の三領域である。判定条件は独立 CRC と wire seq を使い、各領域で prefix 再 replay を維持する。第2フレームまで到達する葉には同じ分割を適用できる。Symex と Solver のどちらが律速かを特定する際は同じ条件で段階別出力を採る。

## Canonical Kani と回帰

| run / filter | verdict / exit | Pass / 観測件数 | 最大 VT (秒) | wall (秒) | CBMC / tree RSS (MiB) |
| --- | --- | ---: | ---: | ---: | ---: |
| [classes](slice18-classes.log.gz) | Pass / 0 | 8 / 8 | 166.956 | 1201.353 | 5356.2 / 8667.9 |
| [empty-header](slice18-empty-header.log.gz) | Pass / 0 | 1 / 1 | 10.980 | 59.581 | 710.9 / 746.4 |
| [empty-incomplete](slice18-empty-incomplete.log.gz) | Pass / 0 | 1 / 1 | 11.083 | 58.200 | 655.6 / 667.3 |
| [exact43-p23](slice18-exact43-p23.log.gz) | Pass / 0 | 1 / 1 | 69.697 | 121.087 | 2371.3 / 4187.0 |
| [exact44-p23](slice18-exact44-p23.log.gz) | Pass / 0 | 1 / 1 | 77.713 | 154.030 | 2454.3 / 4262.7 |
| [kgj02](slice18-kgj02.log.gz) | Pass / 0 | 1 / 1 | 33.293 | 80.800 | 1119.3 / 1986.2 |
| [kgj03](slice18-kgj03.log.gz) | Pass / 0 | 1 / 1 | 24.454 | 71.310 | 957.2 / 1457.1 |
| [mutant-p00-t01](slice18-mutant-p00-t01.log.gz) | Fail (Counterexample) / 1 | 0 / 1 | 43.252 | 95.148 | 1620.7 / 2726.3 |
| [p00-t01](slice18-p00-t01.log.gz) | Pass / 0 | 1 / 1 | 58.312 | 108.462 | 1722.3 / 2847.2 |
| [p00-t20](slice18-p00-t20.log.gz) | Pass / 0 | 3 / 3 | 152.087 | 449.164 | 4318.8 / 6209.7 |
| [p00-t24-q04](slice18-p00-t24-q04.log.gz) | Pass / 0 | 1 / 1 | 107.735 | 160.135 | 2380.0 / 4234.4 |
| [p05-t19](slice18-p05-t19.log.gz) | Pass / 0 | 1 / 1 | 149.089 | 210.293 | 4613.0 / 5431.0 |
| [p08-t16](slice18-p08-t16.log.gz) | Pass / 0 | 1 / 1 | 190.714 | 247.512 | 4762.2 / 6211.4 |
| [p23-t00](slice18-p23-t00.log.gz) | Pass / 0 | 1 / 1 | 128.513 | 182.558 | 2944.9 / 5495.2 |
| [p23-t01](slice18-p23-t01.log.gz) | Pass / 0 | 1 / 1 | 130.416 | 183.842 | 2942.7 / 5240.7 |
| [postrevert-p00-t01](slice18-postrevert-p00-t01.log.gz) | Pass / 0 | 1 / 1 | 57.255 | 102.259 | 1731.9 / 2883.8 |
| [short00](slice18-short00.log.gz) | Pass / 0 | 10 / 10 | 0.473 | 67.814 | 49.3 / 956.0 |
| [short10](slice18-short10.log.gz) | Pass / 0 | 10 / 10 | 26.219 | 164.520 | 1204.7 / 1231.7 |

計 18 回の canonical invocation の wall time 合計は 3718.068 秒。

各 run は Windows から WSL2 Ubuntu で `KANI_PACKAGE=synvelis-gateway KANI_JOBS=1 KANI_HARNESS=<filter> mise run test-formal-kani` を実行した。CBMC process ごとの外側予算は300秒。VT は Kani の Verification Time。スクリプトの wall time には compile/loading を含む。RSS は約1秒間隔の採取で、tree RSS は各 process の採取値の合計である。[実行環境](slice18-environment.txt) と [SHA・検証結果・コマンド](formal-proof-runs.jsonl)。

## Windows OS-L1

| コマンド | exit | 結果 |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | NotRun。Windows os error 206 |
| `mise exec -- cargo fmt -p synvelis-gateway -- --check` | 0 | Pass。package の補助証拠 |
| `mise run check synvelis-gateway` | 0 | Pass |
| `mise run lint synvelis-gateway` | 0 | Pass |
| `mise run test synvelis-gateway` | 0 | Pass |
| `mise run test-formal` | 0 | Pass。gateway 62件、recording 16件 |
| `mise exec -- prek run --files …` | 0 | Pass。PR の変更ファイルを指定 |

[Windows 実走ログ](slice18-native.txt)。GUI-L2 と EXT-L3 はこの変更では NotApplicable。git diff で本番 `gateway.rs` と `journal.rs` の main からの差分が空であることを確認した。

## Mutation と復元

受理済み frame の後に短い末尾が残ると、本番が TornTail の代わりに BadMagic を返すように変異させた。native mutant exit は 101、Kani mutant は Fail / exit 1。復元後の test-formal は exit 0、固定 P00/T01 は Pass / exit 0。変異検出は killed、復元後の再検証は Pass。変異前後の復元済み SHA256 は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC`。[変異差分](slice18-short-tail-mutation.diff)、[変異記録](mutation-runs.jsonl)、[native 結果](slice18-mutation-native.txt)。

## 対象 SHA と受入

本実行のコード対象は `7527e57ebac64869241a103db57ada67ba46deef`。先行の固定 len44 診断は base `5af102bfce555958bb4924adeb62202eae653539` 上の作業ツリーで実施した。実行開始時の HEAD と harness/source hash は実行記録に含めた。中間証跡の commit 75d99d88 はテスト対象のソースを変更していない。全域の Sync Commit は未更新である。44 byte 超、cap 近傍の有効 payload、実行時 allocation failure、file/FS/recovery、Authorization は保証の対象外。ローカル実行は変更範囲の検証であり、統合検証には merge 後の対象 SHA の CI 証拠を要する。独立レビューは単独 dispatch のため NotRun。docs index は Coordinator が統合時に整備する。

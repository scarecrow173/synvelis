# slice37 cost isolation — `trailing::outcomes::p12_t00::first_accepted`

## 判定

slice37 の solo rerun は canonical selective Kani で Pass した。Verification Time は 141.20044 秒で、300 秒 budget を大きく下回る。slice36 の external CBMC timeout は今回の環境では再現しなかった。したがって、production seam や proof boundary を恒久変更する根拠はなく、`journal.rs` と formal harness の意味変更は行わない。

cost 支配因の成分別確定は未確定のまま記録する。少なくとも今回の観測では、固定の入力長だけから `p12_t00` が常に 300 秒を超えるとはいえない。slice36 の timeout は instance-specific spike または環境・solver 状態に依存する marginal cost だった可能性が残る。ただし 1 回の Pass は再発しないことの証明ではない。

## 実測比較

| lane | solver | evidence class | verdict | Verification Time | sampled tree peak RSS | sampled CBMC peak RSS |
| --- | --- | --- | --- | ---: | ---: | ---: |
| `trailing::outcomes::p12_t00::first_accepted` | CaDiCaL | canonical | Pass | 141.20044s | 4,420,916 KiB | 2,088,720 KiB |
| `trailing::outcomes::p11_t00::first_accepted` | CaDiCaL | canonical control | Pass | 251.43196s | 3,602,940 KiB | 2,026,024 KiB |
| `trailing::outcomes::p12_t00::first_accepted` | kissat direct probe 1 | auxiliary | Pass | 79.10472s | 3,486,832 KiB | 1,617,048 KiB |
| `trailing::outcomes::p12_t00::first_accepted` | kissat direct probe 2 | auxiliary | Pass | 86.829025s | 3,651,180 KiB | 1,615,472 KiB |
| `trailing::outcomes::p12_t00::first_accepted` + solver attribute | kissat | canonical adopted | Pass | 255.68484s | 4,761,480 KiB | 1,615,964 KiB |
| `trailing::outcomes::p12_t00::first_accepted` + solver attribute regression | kissat | canonical regression | Pass | 73.90389s | 3,529,764 KiB | 1,616,456 KiB |

p11 control のほうが p12 より 110.23152 秒長い。したがって payload 長が 1 byte 増えることだけでは今回の cost 順序を説明できない。slice35 では p11 accepted は 89.7897 秒、slice36 では p05/p08 accepted は 75.92482/95.358574 秒だった。今回の p11 control は 251.43196 秒だったが、同じ accepted regression は 80.701385 秒で Pass した。process monitor 上の CBMC CPU tick も control では 261.8 秒相当、regression では 84.0 秒相当で、wall-clock だけでなく solver 側の実仕事量が大きく変動している。solver/環境/式生成経路のばらつきが大きく、入力長だけの単純な cost model では説明できない。

## GOTO symbol map 比較

`slice37-p12-t00-first-accepted-pretty-name-map.json` と `slice37-p11-t00-first-accepted-pretty-name-map.json` を比較した。entry 数はともに 7,208 で、`crc32`、`reference_crc`、`replay`、`Vec`、`alloc`、`fmt`、`copy`、`slice` の出現数は一致した。`format` は 0 件である。差分は固定長 array monomorphization に対応し、p12 側には長さ32に対応する `Kj20` を含む symbol が 130 件、p11 側には長さ31に対応する `Kj1f` を含む symbol が 130 件ある。Symbol map からは、CRC/seq constraint、record allocation/copy、payload equality、prefix re-replay、record comparison のどれか一つが p12 固有に増えている形跡は読み取れない。

## 仮説ごとの評価

- CRC/seq constraint: accepted branch は独立 CRC で正しい checksum を構成し、production `crc32` と照合するため主要な solver 入力候補である。ただし p11/p12 の symbol map は同じ構造で、p11 のほうが高costだった。CRC 長が支配する傾向はあるとしても、今回の timeout 原因を CRC/seq constraint だけに断定はできない。
- production record allocation/copy: accepted branch だけが `Vec<JournalRecord>` と payload copy を持つため候補ではある。しかし GOTO symbol map 上の `Vec`/`alloc`/`copy` 出現数は p11/p12 で一致し、p12 固有の増加は見えない。支配因とは判定しなかった。
- direct payload equality: payload 12 byte と 11 byte の差は solver 入力へ影響し得るが、今回の大小関係は逆だった。これだけでは timeout を説明できない。
- prefix re-replay: accepted branch だけが verified prefix の再 replay を行う。negative sibling が低costで accepted が高costという slice36 の構造的観測と整合する候補だが、staged variant を作らずに分離はできなかった。支配因とは断定しない。
- record-by-record comparison: 1 record の seq・len・byte comparison は残っているが、p11/p12 で symbol map は同じ構造である。これ単独の支配因とは判定しなかった。

## staged variant を採用しなかった理由

solo rerun が 141.20044 秒の Pass で、300 秒境界近傍でも高costでもなかったため、spec の conditional branch に従い oracle を落とす staged proof-only variant は作らなかった。oracle を落とす variant は因果切り分け用 auxiliary probe にすぎず、今回の Pass をさらに強い証拠へ変えるものではない。未採用 variant はないので revert 対象もない。

## solver 対照

direct cargo/kani `--solver kissat` probe は auxiliary として2回実行し、両方 Pass だった。Verification Time は 79.10472 秒と 86.829025 秒で、同じ入力に対する default CaDiCaL solo rerun の 141.20044 秒より低かった。runner は `--solver` 入口を持たないため、この probe 自体は canonical verdict や coverage に使わない。proof weakening ではなく、再現も確認できたため、対象 child にだけ `#[kani::solver(kissat)]` を付ける恒久変更を採用した。採用後の最初の canonical selective Kani は Verification Time 255.68484 秒で Pass し、auxiliary probe の 79.10472/86.829025 秒と大きく異なった。ただし最終 regression で同じ harness を再実行したところ Verification Time 73.90389 秒で Pass し、kissat probe と同程度の cost も canonical lane で再現した。2回の canonical 結果が 255.68484/73.90389 秒と大きく離れているため、安定した高速化保証にはならないが、kissat attribute が常に高costという観測でもない。この差は solver 性能だけでなく、compile/cache 状態、WSL/host CPU 実行条件、Kani driver の経路差を含む可能性がある。`slice37-solver-attribute-metadata.json` の Kani metadata 抜粋では、採用後 harness の `solver` が `Kissat`、unwind が 48 であることを確認できたため、attribute 未到達が原因ではない。一方で process monitor 上の CBMC CPU tick は direct probe 73.6/79.6 秒、canonical adopted run 246.0 秒で、wall-clock だけでなく solver 側の実仕事量も増えている。global `--solver kissat` override と harness-local attribute で solver 呼び出し経路が完全に同じではない可能性、または式生成・前処理の差が残る。直列実行と no competing Kani workload は維持したが、この変動要因までは分離できていない。したがって kissat attribute は Pass を得た solver-specific な boundary 対策として記録し、支配因の確定や高速化保証としては扱わない。runner や dependency の変更ではないことを report と PR 本文へ明記する。

## 結論

採用する対策は、対象 `first_accepted` child に限った `#[kani::solver(kissat)]` である。入力領域、assume、oracle、production seam、wire 検査順、payload copy、prefix re-replay、record comparison、unwind は変更しない。finer split と production seam 変更は採用しない。coverage accounting は既存 `first_accepted` 1 child の Pass として数え、511 rows・192 Pass / 319 Required-or-NotRun / 0 Fail を期待する。actual verdict と照合した最終 accounting は `slice37-coverage-audit.json` と `slice37-report.md` を正本とする。

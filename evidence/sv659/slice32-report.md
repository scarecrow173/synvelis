# slice32 evidence report — K-GJ-01 gateway replay proof decomposition

## 概要

slice32 では、fixed-length short-tail の3 parent `trailing::p08::t00`、`trailing::p13::t08`、`trailing::p02::t15` を、既存 `short_tail_outcomes!` macro を再利用して first outcome shard へ coverage-preserving に分解した。新規9 shard はすべて Required / Pass であり、Verification Time 300秒以内、failed checks 0、exit 0、`VERIFICATION:- SUCCESSFUL` を満たす。K-GJ-01 全域、44 byte超、cap 近傍、file/FS/recovery、Authorization/Recovery、全域 Sync Commit はこの slice の保証範囲外であり、Required / NotRun のままである。

coverage accounting は、slice31 の481行から親3行を外した478行へ子9行を加え、487行・156 Pass / 331 Required or NotRun / 0 Fail である。親行と子行の二重計上はない。詳細は `slice32-coverage-audit.json` と `slice32-matrix.tsv` を参照する。

## target freeze と main 追従

proof code 変更前に `slice32-target-audit.json` へ exact shard ID を freeze した。対象は次の通りである。

- `trailing::p08::t00`（n=28、P=8、T=0）→ `trailing::outcomes::p08_t00::*`
- `trailing::p13::t08`（n=41、P=13、T=8）→ `trailing::outcomes::p13_t08::*`
- `trailing::p02::t15`（n=37、P=2、T=15）→ `trailing::outcomes::p02_t15::*`

いずれも source matrix で Required / NotRun の trailing parent であり、slice19〜31 の replacement matrix と既存 outcome macro invocation に存在しなかった。T < 16 では受理後に第2ヘッダーへ到達しない。完全な先頭フレームについて、格納 checksum S、独立 CRC C、wire seq s に対し、S ≠ C、S = C かつ s ≠ 0、S = C かつ s = 0 の3領域は排他的かつ網羅的である。受理時は T=0 なら `CleanEnd`、T>0 なら `TornTail` で停止する。

dispatch 時の `origin/main` は `ea77cae428fbef814feb59c189b6fe0c11566337` だった。作業中に `bb310aa57fd8080be4cb3581ba7f939ca6632ff9` へ進んだため fast-forward で取り込んだ。`c906f3c35b96d7382c2b79175bb18f6399ed8c64..bb310aa57fd8080be4cb3581ba7f939ca6632ff9` のうち `formal_journal`、`journal.rs`、slice659 docs、`evidence/sv659` に差分はなく、proof source/harness hash は変わらない。記録は `slice32-main-followup.txt` にある。新規 parent lane は `ea77cae` 時点で開始し、後続 regression lane の一部は `bb310aa` 後に開始したため ledger の target SHA は混在するが、proof 対象ファイルの同一性は hash と restricted diff で確認できる。

## 実行環境と Pass 判定

Kani は WSL2 Ubuntu、Kani 0.68.0、CBMC 6.11.0 で実行した。すべての selective lane は `KANI_JOBS=1` で直列であり、audio-lens#274、他の Kani slice、手動 CBMC と同時実行していない。実行前の WSL memory 観測では available memory は約30 GiB で、31 GiB 級の競合 process はなかった。記録は `slice32-wsl-precheck.txt` を参照する。

子 shard を Pass と記録した条件は、exit 0、runner verdict pass、failed checks 0、raw output の `VERIFICATION:- SUCCESSFUL`、Kani Verification Time 300秒以内、かつ少なくとも1件の harness match である。zero match、timeout、inconclusive、external stop、OOM、unwinding failure は Pass にしていない。runner/shell wall-clock には compile/loading を含むため Verification Time と混同しない。

resource saturation は `.process.jsonl.gz` に1秒間隔で記録した。新規 parent lane の最大 sampled tree RSS は p13-t08 の3,968,968 KiB、最大 sampled CBMC RSS は同じく2,250,264 KiB であった。regression lane を含む最大は slice26代表（`proofs::replay_class_payload24_outcomes::accepted`）の sampled tree RSS 5,900,064 KiB、sampled CBMC RSS 3,601,644 KiB であった。これらは sampling peak であり、true instantaneous peak の下界である。外部 process や compile lock だけから性能因果は主張しない。slice26代表は shell wall 300.086s だったが、runner は自然終了し、Verification Time 223.6897s・exit 0・`VERIFICATION:- SUCCESSFUL` だったため Pass とした。

## 新規 parent batch

| parent context | verdict | exit | harness | Verification Time 合計 / 最大 | shell wall | sampled tree / CBMC peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `slice32-p08-t00` | Pass | 0 | 3 | 137.422234s / 77.08915s | 245.300s | 3,683,840 / 1,964,052 KiB |
| `slice32-p13-t08` | Pass | 0 | 3 | 153.094074s / 82.80859s | 220.907s | 3,968,968 / 2,250,264 KiB |
| `slice32-p02-t15` | Pass | 0 | 3 | 101.728438s / 50.140522s | 164.482s | 3,221,780 / 1,717,164 KiB |

### child shard の Verification Time

| parent | child | verdict | Verification Time |
| --- | --- | --- | ---: |
| p08-t00 | `first_bad_checksum` | Pass | 29.589014s |
| p08-t00 | `first_sequence_gap` | Pass | 30.74407s |
| p08-t00 | `first_accepted` | Pass | 77.08915s |
| p13-t08 | `first_bad_checksum` | Pass | 35.44635s |
| p13-t08 | `first_sequence_gap` | Pass | 34.839134s |
| p13-t08 | `first_accepted` | Pass | 82.80859s |
| p02-t15 | `first_bad_checksum` | Pass | 27.470976s |
| p02-t15 | `first_sequence_gap` | Pass | 24.11694s |
| p02-t15 | `first_accepted` | Pass | 50.140522s |

accepted shard が最も高コストである傾向は今回も見える。ただし、Verification Time は payload 長・停止位置・symbolic byte 数だけから一意に因果を断定できるものではなく、ここでは因果を主張せず実測値だけを記録する。

## regression lanes

| lane | filter | verdict | exit | harness | VT max / sum | shell wall | cause |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| len00〜09 | `replay_exact_len0` | Pass | 0 | 10 | 0.497955s / 4.315207s | 70.327s | - |
| len10〜19 | `replay_exact_len1` | Pass | 0 | 10 | 32.169544s / 104.200546s | 208.124s | - |
| 先頭ヘッダー拒否 | `replay_partition_bad_header_bounded` | Pass | 0 | 1 | 10.418116s / 10.418116s | 58.866s | - |
| 先頭フレーム不足 | `replay_partition_incomplete_first_frame_bounded` | Pass | 0 | 1 | 10.389817s / 10.389817s | 60.009s | - |
| K-GJ-02 | `encode_replay_roundtrip_bounded` | Pass | 0 | 1 | 35.759926s / 35.759926s | 86.205s | - |
| K-GJ-03 | `nonzero_seq_is_gap_bounded` | Pass | 0 | 1 | 28.273800s / 28.273800s | 82.645s | - |
| class outcome 代表 | `proofs::replay_class_payload00_outcomes::bad_checksum` | Pass | 0 | 1 | 23.173317s / 23.173317s | 72.334s | - |
| slice20代表 | `trailing::outcomes::p20_t04::first_bad_checksum` | Pass | 0 | 1 | 39.620922s / 39.620922s | 89.775s | - |
| slice21代表 | `trailing::outcomes::p00_t16::accepted_declared_length` | Pass | 0 | 1 | 40.719770s / 40.719770s | 91.121s | - |
| slice22代表 | `trailing::outcomes::p01_t17::accepted_bad_version` | Pass | 0 | 1 | 73.375470s / 73.375470s | 129.380s | - |
| slice23代表 | `trailing::outcomes::p05_t07::first_sequence_gap` | Pass | 0 | 1 | 25.943850s / 25.943850s | 74.570s | - |
| slice24代表 | `trailing::outcomes::p01_t00::first_bad_checksum` | Pass | 0 | 1 | 22.268078s / 22.268078s | 70.843s | - |
| slice25代表 | `trailing::outcomes::p02_t00::first_accepted` | Pass | 0 | 1 | 64.224420s / 64.224420s | 118.038s | - |
| slice26代表 | `proofs::replay_class_payload24_outcomes::accepted` | Pass | 0 | 1 | 223.689700s / 223.689700s | 300.086s | - |
| slice27代表 | `trailing::outcomes::p03_t00::first_accepted` | Pass | 0 | 1 | 71.592995s / 71.592995s | 138.618s | - |
| slice28代表 | `trailing::outcomes::p04_t00::first_bad_checksum` | Pass | 0 | 1 | 24.761732s / 24.761732s | 74.793s | - |
| slice29代表 | `trailing::outcomes::p05_t00::first_bad_checksum` | Pass | 0 | 1 | 27.592035s / 27.592035s | 79.039s | - |
| slice30代表 | `trailing::outcomes::p06_t00::first_bad_checksum` | Pass | 0 | 1 | 27.681742s / 27.681742s | 77.383s | - |
| slice31代表 | `trailing::outcomes::p07_t00::first_bad_checksum` | Pass | 0 | 1 | 29.757315s / 29.757315s | 79.141s | - |

今回の regression lane はすべて Pass であった。未完走があった lane は Required or NotRun と cause 分類へ残し、achieved coverage や Pass に数えない方針である。slice26代表は高コストだったが自然終了しており、外部停止や resource limit を Pass と混同していない。

## mutation / revert

mutation は `crates/synvelis-gateway/src/journal.rs` の first-frame wire inspection order を一時的に逆転し、sequence gap を checksum mismatch より先に返す変異を使った。恒久 production 変更ではなく、最終 diff には残っていない。mutation diff は `slice32-crc-priority-mutation.diff`、ledger entry は `M-SV659-GATEWAY-CRC-PRIORITY-SLICE32` である。

| lane | 結果 | 検出/再確認 |
| --- | --- | --- |
| mutant native `mise run test-formal` | exit 101 / Fail | `payload00_classification_and_nonempty_prefix` が `SequenceGap` vs `BadChecksum` の優先順位反転を検出 |
| mutant Kani `trailing::outcomes::p08_t00::first_bad_checksum` | exit 1 / `VERIFICATION:- FAILED` | 1/688 failed checks、Verification Time 28.107262s、反例で検出 |
| byte-exact revert | Pass | baseline/revert SHA256 はともに `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC`、`git diff` exit 0 |
| post-revert native `mise run test-formal` | exit 0 / Pass | gateway 63件、recording 16件 |
| post-revert Kani 同 child | exit 0 / `VERIFICATION:- SUCCESSFUL` | 0/688 failed checks、Verification Time 28.778477s |

mutant SHA256 は `CD0149C9F0BAB72A36790F1A88C42F547889AE2B7CE16EE63C69A1E8A49CBEDA` だった。mutation ledger verdict は `killed` であり、両 lane が検出し、byte-exact revert 後の両 lane が再 Pass した場合にだけ付ける条件を満たす。mutant Kani の sampled tree/CBMC peak RSS は 1,768,928 / 1,132,896 KiB、post-revert は 1,718,572 / 1,081,976 KiB だった。

## Windows OS-L1 native/package 検証

| lane | verdict | exit | 分類 | 証跡 |
| --- | --- | ---: | --- | --- |
| `mise run fmt-check` | NotRun | 1 | InfrastructureFailure。Windows os error 206（ファイル名または拡張子が長すぎます）で runner 自体が起動できない環境制約。proof failure や product failure ではない | `slice32-native.log.gz` |
| `mise exec -- cargo fmt -p synvelis-gateway -- --check` | Pass | 0 | 補助証拠（canonical = mise） | 同上 |
| `mise run check synvelis-gateway` | Pass | 0 | OS-L1 | 同上 |
| `mise run lint synvelis-gateway` | Pass | 0 | OS-L1 | 同上 |
| `mise run test synvelis-gateway` | Pass | 0 | OS-L1 | 同上 |
| `mise run test-formal` | Pass | 0 | OS-L1。gateway formal journal 63件、recording formal journal 16件 | 同上 |
| `mise exec -- prek run --all-files` | Pass | 0 | staged-file hygiene / actionlint | `slice32-prek.log.gz` |

## pstack Verification 分類

- Runtime Verification: Pass。mise canonical の `check` / `lint` / `test` / `test-formal` は `synvelis-gateway` スコープで exit 0。`fmt-check` のみ Windows os error 206 の InfrastructureFailure であり、`cargo fmt -p synvelis-gateway -- --check` の補助証拠は exit 0。
- Formal Verification: Pass。新規9 outcome shard、len00〜19、先頭ヘッダー拒否、先頭フレーム不足、K-GJ-02、K-GJ-03、class outcome 代表、slice20〜31代表を selective に実走した。ただし個々の lane verdict は上の表どおりであり、未完走は Pass に数えない。
- Mutation Verification: Pass。CRC/sequence inspection-order mutation は native と selective Kani の両方で検出され、byte-exact revert 後に両方が再 Pass した。ledger verdict は `killed`。
- session-subagent: NotRun。本 task は sub-dispatch 禁止であり、pstack セッション内 subagent による独立検証は実行しなかった。Verification 分類は本 worker が収集した runner JSON、raw log、ledger、process monitor の直接証拠に基づく。

## ローカル検証と統合検証

この report の mise/native/selective Kani/mutation 結果はローカル検証であり、merge 後の main 統合受入ではない。`ci.yml` は `workflow_dispatch` 専用で push/PR trigger がなく、user directive により手動 dispatch を routine gate にしないため、worker branch CI は NotRun とする。main での統合検証は merge 後の Daily CI が担う。PR 本文にも同じ区別を記録する。

## 残件

- K-GJ-01 全域は Required / NotRun。今回 Pass したのは3 parent 分の固定長 short-tail outcome shard と regression representative だけである。
- 44 byte超、cap 近傍の有効 payload、file/FS/recovery、Authorization/Recovery、製品全体は保証範囲外。
- 全域 Sync Commit は K-GJ-01 が全域 Pass するまで更新しない。
- docs index（`docs/**/README.md`）は worker lease 外であり、Coordinator が統合時に整備する。

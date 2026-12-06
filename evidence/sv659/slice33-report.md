# slice33 evidence report — K-GJ-01 gateway replay proof decomposition

## 概要

slice33 では、fixed-length short-tail の3 parent `trailing::p09::t00`、`trailing::p14::t08`、`trailing::p01::t15` を、既存 `short_tail_outcomes!` macro を再利用して first outcome shard へ coverage-preserving に分解した。新規9 shard はすべて Required / Pass であり、Verification Time 300秒以内、failed checks 0、exit 0、`VERIFICATION:- SUCCESSFUL` を満たす。K-GJ-01 全域、44 byte超、cap 近傍、file/FS/recovery、Authorization/Recovery、全域 Sync Commit はこの slice の保証範囲外であり、Required / NotRun のままである。

coverage accounting は、slice32 の487行から親3行を外した484行へ子9行を加え、493行・165 Pass / 328 Required or NotRun / 0 Fail である。親行と子行の二重計上はない。詳細は `slice33-coverage-audit.json` と `slice33-matrix.tsv` を参照する。

## target freeze と main 追従

proof code 変更前に `slice33-target-audit.json` へ exact shard ID を freeze した。対象は次の通りである。

- `trailing::p09::t00`（n=29、P=9、T=0）→ `trailing::outcomes::p09_t00::*`
- `trailing::p14::t08`（n=42、P=14、T=8）→ `trailing::outcomes::p14_t08::*`
- `trailing::p01::t15`（n=36、P=1、T=15）→ `trailing::outcomes::p01_t15::*`

いずれも source matrix で Required / NotRun の trailing parent であり、slice19〜32 の replacement matrix と既存 outcome macro invocation に存在しなかった。T < 16 では受理後に第2ヘッダーへ到達しない。完全な先頭フレームについて、格納 checksum S、独立 CRC C、wire seq s に対し、S ≠ C、S = C かつ s ≠ 0、S = C かつ s = 0 の3領域は排他的かつ網羅的である。受理時は T=0 なら `CleanEnd`、T>0 なら `TornTail` で停止する。

dispatch 時の `origin/main` は `f305ab2fe81a5268ed701e17ef2c9f31974a7bea` であり、最終 fetch でも同じ SHA のままだった。したがって main drift と target 無効化はなく、proof lane は同一の base 上で実行された。proof 対象ファイルの hash は ledger metadata、最終 fetch 記録は `slice33-main-followup.txt` にある。

## 実行環境と Pass 判定

Kani は WSL2 Ubuntu、Kani 0.68.0、CBMC 6.11.0 で実行した。すべての selective lane は `KANI_JOBS=1` で直列であり、audio-lens#274、他の Kani slice、手動 CBMC と同時実行していない。実行前の WSL memory 観測では available memory は約30 GiB で、31 GiB 級の競合 process はなかった。記録は `slice33-wsl-precheck.txt` を参照する。

子 shard を Pass と記録した条件は、exit 0、runner verdict pass、failed checks 0、raw output の `VERIFICATION:- SUCCESSFUL`、Kani Verification Time 300秒以内、かつ少なくとも1件の harness match である。zero match、timeout、inconclusive、external stop、OOM、unwinding failure は Pass にしていない。runner/shell wall-clock には compile/loading を含むため Verification Time と混同しない。

resource saturation は `.process.jsonl.gz` に1秒間隔で記録した。全 lane の最大 sampled tree RSS は `slice33-slice26-representative` の 6,263,396 KiB、最大 sampled CBMC RSS は `slice33-slice26-representative` の 3,643,916 KiB であった。これらは sampling peak であり、true instantaneous peak の下界である。外部 process や compile lock だけから性能因果は主張しない。K-GJ-02 lane は shell wall 421.3115s だったが、runner は自然終了し、Verification Time 128.90343s・exit 0・`VERIFICATION:- SUCCESSFUL` だったため Pass とした。shell wall には compile/loading を含む。

## 新規 parent batch

| parent context | verdict | exit | harness | Verification Time 合計 / 最大 | shell wall | sampled tree / CBMC peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `p09-t00` | Pass | 0 | 3 | 527.70134s / 238.45827s | 887.88638s | 4,546,592 / 2,131,296 KiB |
| `p14-t08` | Pass | 0 | 3 | 254.188165s / 117.94791s | 398.317565s | 4,549,568 / 2,291,688 KiB |
| `p01-t15` | Pass | 0 | 3 | 106.846594s / 59.671135s | 172.539225s | 3,291,520 / 1,663,348 KiB |

### child shard の Verification Time

| parent | child | verdict | Verification Time |
| --- | --- | --- | ---: |
| p09-t00 | `first_accepted` | Pass | 238.45827s |
| p09-t00 | `first_sequence_gap` | Pass | 146.3062s |
| p09-t00 | `first_bad_checksum` | Pass | 142.93687s |
| p14-t08 | `first_accepted` | Pass | 117.94791s |
| p14-t08 | `first_sequence_gap` | Pass | 67.414215s |
| p14-t08 | `first_bad_checksum` | Pass | 68.82604s |
| p01-t15 | `first_accepted` | Pass | 59.671135s |
| p01-t15 | `first_sequence_gap` | Pass | 23.894354s |
| p01-t15 | `first_bad_checksum` | Pass | 23.281105s |

Verification Time は payload 長・停止位置・symbolic byte 数だけから一意に因果を断定できるものではない。ここでは因果を主張せず実測値だけを記録する。

## regression lanes

| lane | filter | verdict | exit | harness | VT max / sum | shell wall | cause |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| len00〜09 | `replay_exact_len0` | Pass | 0 | 10 | 0.584243s / 4.690375s | 74.118901s | - |
| len10〜19 | `replay_exact_len1` | Pass | 0 | 10 | 61.81133s / 136.72107s | 218.864155s | - |
| 先頭ヘッダー拒否 | `replay_partition_bad_header_bounded` | Pass | 0 | 1 | 13.257548s / 13.257548s | 62.179302s | - |
| 先頭フレーム不足 | `replay_partition_incomplete_first_frame_bounded` | Pass | 0 | 1 | 46.93383s / 46.93383s | 281.563093s | - |
| K-GJ-02 | `encode_replay_roundtrip_bounded` | Pass | 0 | 1 | 128.90343s / 128.90343s | 421.3115s | - |
| K-GJ-03 | `nonzero_seq_is_gap_bounded` | Pass | 0 | 1 | 42.99108s / 42.99108s | 143.763326s | - |
| class outcome 代表 | `proofs::replay_class_payload00_outcomes::bad_checksum` | Pass | 0 | 1 | 39.725193s / 39.725193s | 102.298594s | - |
| slice20代表 | `trailing::outcomes::p20_t04::first_bad_checksum` | Pass | 0 | 1 | 78.31285s / 78.31285s | 161.352865s | - |
| slice21代表 | `trailing::outcomes::p00_t16::accepted_declared_length` | Pass | 0 | 1 | 46.686485s / 46.686485s | 102.772761s | - |
| slice22代表 | `trailing::outcomes::p01_t17::accepted_bad_version` | Pass | 0 | 1 | 82.46661s / 82.46661s | 138.601954s | - |
| slice23代表 | `trailing::outcomes::p05_t07::first_sequence_gap` | Pass | 0 | 1 | 26.22368s / 26.22368s | 76.309599s | - |
| slice24代表 | `trailing::outcomes::p01_t00::first_bad_checksum` | Pass | 0 | 1 | 23.910616s / 23.910616s | 72.9841s | - |
| slice25代表 | `trailing::outcomes::p02_t00::first_accepted` | Pass | 0 | 1 | 50.550385s / 50.550385s | 102.27981s | - |
| slice26代表 | `proofs::replay_class_payload24_outcomes::accepted` | Pass | 0 | 1 | 123.034s / 123.034s | 183.447198s | - |
| slice27代表 | `trailing::outcomes::p03_t00::first_accepted` | Pass | 0 | 1 | 102.22422s / 102.22422s | 161.448563s | - |
| slice28代表 | `trailing::outcomes::p04_t00::first_bad_checksum` | Pass | 0 | 1 | 25.119667s / 25.119667s | 105.473923s | - |
| slice29代表 | `trailing::outcomes::p05_t00::first_bad_checksum` | Pass | 0 | 1 | 26.950615s / 26.950615s | 76.492517s | - |
| slice30代表 | `trailing::outcomes::p06_t00::first_bad_checksum` | Pass | 0 | 1 | 26.850744s / 26.850744s | 76.71812s | - |
| slice31代表 | `trailing::outcomes::p07_t00::first_bad_checksum` | Pass | 0 | 1 | 28.326687s / 28.326687s | 77.359573s | - |
| slice32代表 | `trailing::outcomes::p08_t00::first_bad_checksum` | Pass | 0 | 1 | 28.834364s / 28.834364s | 78.059212s | - |

未完走があった lane は Required or NotRun と cause 分類へ残し、achieved coverage や Pass に数えない方針である。

## mutation / revert

mutation は `crates/synvelis-gateway/src/journal.rs` の first-frame wire inspection order を一時的に逆転し、sequence gap を checksum mismatch より先に返す変異を使った。恒久 production 変更ではなく、最終 diff には残っていない。mutation diff は `slice33-crc-priority-mutation.diff`、ledger entry は `M-SV659-GATEWAY-CRC-PRIORITY-SLICE33` である。

| lane | 結果 | 検出/再確認 |
| --- | --- | --- |
| mutant native `mise run test-formal` | exit 101 / Fail | `payload00_classification_and_nonempty_prefix` 等の native oracle 結果を `slice33-mutation-native.log.gz` に記録 |
| mutant Kani `trailing::outcomes::p09_t00::first_bad_checksum` | exit 1 / failed | 1 failed checks、VT 28.60705s、raw log に反例を記録 |
| byte-exact revert | Pass | baseline/revert SHA256 の一致と `git diff` exit を `slice33-mutation-native.log.gz` に記録。revert SHA256 は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC` |
| post-revert native `mise run test-formal` | exit 0 / Pass | 同一 native lane の再実行 |
| post-revert Kani 同 child | exit 0 / passed | 0 failed checks、VT 31.042362s |

mutant SHA256 は `CD0149C9F0BAB72A36790F1A88C42F547889AE2B7CE16EE63C69A1E8A49CBEDA` だった。mutation ledger verdict は `killed` であり、両 lane が検出し、byte-exact revert 後の両 lane が再 Pass した場合にだけ `killed` とする条件を使う。

## Windows OS-L1 native/package 検証

| lane | verdict | exit | 分類 | 証跡 |
| --- | --- | ---: | --- | --- |
| `mise run fmt-check` | NotRun | 1 | InfrastructureFailure。Windows os error 206 の場合は runner 自体が起動できない環境制約であり、proof failure や product failure ではない | `slice33-native.log.gz` |
| `mise exec -- cargo fmt -p synvelis-gateway -- --check` | Pass | 0 | 補助証拠（canonical = mise） | `slice33-native.log.gz` |
| `mise run check synvelis-gateway` | Pass | 0 | OS-L1 | `slice33-native.log.gz` |
| `mise run lint synvelis-gateway` | Pass | 0 | OS-L1 | `slice33-native.log.gz` |
| `mise run test synvelis-gateway` | Pass | 0 | OS-L1 | `slice33-native.log.gz` |
| `mise run test-formal` | Pass | 0 | OS-L1。gateway formal journal 63件、recording formal journal 16件 | `slice33-native.log.gz` |
| `mise exec -- prek run --all-files` | Pass | 0 | staged-file hygiene / actionlint | `slice33-prek.log.gz` |

## pstack Verification 分類

- Runtime Verification: 実行結果は Windows OS-L1 native/package 検証の表どおりである。`fmt-check` が Windows os error 206 で失敗した場合は InfrastructureFailure であり、`cargo fmt -p synvelis-gateway -- --check` の補助証拠と混同しない。
- Formal Verification: 新規9 outcome shard、len00〜19、先頭ヘッダー拒否、先頭フレーム不足、K-GJ-02、K-GJ-03、class outcome 代表、slice20〜32代表を selective に実走した。個々の lane verdict は上の表どおりであり、未完走は Pass に数えない。
- Mutation Verification: mutation ledger verdict と native/Kani の検出、byte-exact revert、post-revert 再実行の結果は mutation / revert 節のとおりである。
- session-subagent: NotRun。本 task は Orca worker の sub-dispatch 禁止であり、pstack セッション内 subagent による独立検証は実行しなかった。Verification 分類は本 worker が収集した runner JSON、raw log、ledger、process monitor の直接証拠に基づく。

## ローカル検証と統合検証

この report の mise/native/selective Kani/mutation 結果はローカル検証であり、merge 後の main 統合受入ではない。`ci.yml` は `workflow_dispatch` 専用で push/PR trigger がなく、user directive により手動 dispatch を routine gate にしないため、worker branch CI は NotRun とする。main での統合検証は merge 後の Daily CI が担う。PR 本文にも同じ区別を記録する。

## 残件

- K-GJ-01 全域は Required / NotRun。今回の保証は3 parent 分の固定長 short-tail outcome shard と regression representative に限られる。
- 44 byte超、cap 近傍の有効 payload、file/FS/recovery、Authorization/Recovery、製品全体は保証範囲外。
- 全域 Sync Commit は K-GJ-01 が全域 Pass するまで更新しない。
- docs index（`docs/**/README.md`）は worker lease 外であり、Coordinator が統合時に整備する。

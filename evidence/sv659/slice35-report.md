# slice35 evidence report — K-GJ-01 gateway replay proof decomposition

## 概要

slice35 では、fixed-length short-tail の3 parent `trailing::p11::t00`、`trailing::p16::t08`、`trailing::p09::t14` を、既存 `short_tail_outcomes!` macro を再利用して first outcome shard へ coverage-preserving に分解した。新規9 shard はすべて Required / Pass であり、Verification Time 300秒以内、failed checks 0、exit 0、`VERIFICATION:- SUCCESSFUL` を満たす。K-GJ-01 全域、44 byte超、cap 近傍、file/FS/recovery、Authorization/Recovery、全域 Sync Commit はこの slice の保証範囲外であり、Required / NotRun のままである。

coverage accounting は、slice34 の499行から親3行を外した496行へ子9行を加え、505行・183 Pass / 322 Required or NotRun / 0 Fail である。親行と子行の二重計上はない。詳細は `slice35-coverage-audit.json` と `slice35-matrix.tsv` を参照する。T=15 系列（P00〜P09）は slice34 で完結済みであり、slice35 で新たに完了させる系列ではない。`trailing::p16::t08` が Pass 側へ移っても T=8 には P00〜P05 が残り、`trailing::p09::t14` が Pass 側へ移っても T=14 には P00〜P08 が残るため、いずれも完了宣言しない。

## target freeze と main 追従

proof code 変更前に `slice35-target-audit.json` へ exact shard ID を freeze した。対象は次の通りである。

- `trailing::p11::t00`（n=31、P=11、T=0）→ `trailing::outcomes::p11_t00::*`
- `trailing::p16::t08`（n=44、P=16、T=8）→ `trailing::outcomes::p16_t08::*`
- `trailing::p09::t14`（n=43、P=9、T=14）→ `trailing::outcomes::p09_t14::*`

いずれも source matrix で Required / NotRun の trailing parent であり、slice19〜34 の replacement matrix と既存 outcome macro invocation に存在しなかった。T < 16 では受理後に第2ヘッダーへ到達しない。完全な先頭フレームについて、格納 checksum S、独立 CRC C、wire seq s に対し、S ≠ C、S = C かつ s ≠ 0、S = C かつ s = 0 の3領域は排他的かつ網羅的である。受理時は T=0 なら `CleanEnd`、T>0 なら `TornTail` で停止する。

dispatch 時の `origin/main` は `f6e1651fad728b48952e3c8c3366e833ec5d33d6` であり、最終 fetch でも同じ SHA のままだった。したがって main drift と target 無効化はなく、proof lane は同一の base 上で実行された。proof 対象ファイルの hash は ledger metadata、最終 fetch 記録は `slice35-main-followup.txt` にある。

## 実行環境と Pass 判定

Kani は WSL2 Ubuntu、Kani 0.68.0、CBMC 6.11.0 で実行した。すべての selective lane は `KANI_JOBS=1` で直列であり、audio-lens#274、他の Kani slice、手動 CBMC と同時実行していない。実行前の WSL memory 観測では available memory は約30 GiB で、31 GiB 級の競合 process はなかった。記録は `slice35-wsl-precheck.txt` を参照する。

子 shard を Pass と記録した条件は、exit 0、runner verdict pass、failed checks 0、raw output の `VERIFICATION:- SUCCESSFUL`、Kani Verification Time 300秒以内、かつ少なくとも1件の harness match である。zero match、timeout、inconclusive、external stop、OOM、unwinding failure は Pass にしていない。runner/shell wall-clock には compile/loading を含むため Verification Time と混同しない。

resource saturation は `.process.jsonl.gz` に1秒間隔で記録した。全 lane の最大 sampled tree RSS は `slice35-slice26-representative` の 5,850,464 KiB、最大 sampled CBMC RSS は `slice35-slice26-representative` の 3,615,460 KiB であった。これらは sampling peak であり、true instantaneous peak の下界である。外部 process や compile lock だけから性能因果は主張しない。shell wall には compile/loading を含む。

## 新規 parent batch

| parent context | verdict | exit | harness | Verification Time 合計 / 最大 | shell wall | sampled tree / CBMC peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `p11-t00` | Pass | 0 | 3 | 159.587503s / 89.7897s | 239.67636s | 3,620,272 / 2,051,612 KiB |
| `p16-t08` | Pass | 0 | 3 | 179.158414s / 99.76539s | 229.840803s | 4,287,740 / 2,458,528 KiB |
| `p09-t14` | Pass | 0 | 3 | 154.580687s / 82.93545s | 205.212004s | 4,272,924 / 2,116,024 KiB |

### child shard の Verification Time

| parent | child | verdict | Verification Time |
| --- | --- | --- | ---: |
| p11-t00 | `first_accepted` | Pass | 89.7897s |
| p11-t00 | `first_sequence_gap` | Pass | 34.818253s |
| p11-t00 | `first_bad_checksum` | Pass | 34.97955s |
| p16-t08 | `first_accepted` | Pass | 99.76539s |
| p16-t08 | `first_sequence_gap` | Pass | 39.746784s |
| p16-t08 | `first_bad_checksum` | Pass | 39.64624s |
| p09-t14 | `first_accepted` | Pass | 82.93545s |
| p09-t14 | `first_sequence_gap` | Pass | 36.172787s |
| p09-t14 | `first_bad_checksum` | Pass | 35.47245s |

Verification Time は payload 長・停止位置・symbolic byte 数だけから一意に因果を断定できるものではない。ここでは因果を主張せず実測値だけを記録する。

## regression lanes

| lane | filter | verdict | exit | harness | VT max / sum | shell wall | cause |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| len00〜09 | `replay_exact_len0` | Pass | 0 | 10 | 0.521578s / 4.654795s | 68.767213s | - |
| len10〜19 | `replay_exact_len1` | Pass | 0 | 10 | 24.27569s / 98.874324s | 160.168362s | - |
| 先頭ヘッダー拒否 | `replay_partition_bad_header_bounded` | Pass | 0 | 1 | 10.887292s / 10.887292s | 56.618748s | - |
| 先頭フレーム不足 | `replay_partition_incomplete_first_frame_bounded` | Pass | 0 | 1 | 11.273819s / 11.273819s | 56.7092s | - |
| K-GJ-02 | `encode_replay_roundtrip_bounded` | Pass | 0 | 1 | 36.712875s / 36.712875s | 82.605062s | - |
| K-GJ-03 | `nonzero_seq_is_gap_bounded` | Pass | 0 | 1 | 25.505247s / 25.505247s | 71.555532s | - |
| class outcome 代表 | `proofs::replay_class_payload00_outcomes::bad_checksum` | Pass | 0 | 1 | 25.759127s / 25.759127s | 71.896059s | - |
| slice20代表 | `trailing::outcomes::p20_t04::first_bad_checksum` | Pass | 0 | 1 | 48.816784s / 48.816784s | 96.182356s | - |
| slice21代表 | `trailing::outcomes::p00_t16::accepted_declared_length` | Pass | 0 | 1 | 53.532513s / 53.532513s | 102.697254s | - |
| slice22代表 | `trailing::outcomes::p01_t17::accepted_bad_version` | Pass | 0 | 1 | 84.276245s / 84.276245s | 131.443717s | - |
| slice23代表 | `trailing::outcomes::p05_t07::first_sequence_gap` | Pass | 0 | 1 | 28.71506s / 28.71506s | 75.410362s | - |
| slice24代表 | `trailing::outcomes::p01_t00::first_bad_checksum` | Pass | 0 | 1 | 24.894115s / 24.894115s | 71.240465s | - |
| slice25代表 | `trailing::outcomes::p02_t00::first_accepted` | Pass | 0 | 1 | 56.0461s / 56.0461s | 102.04668s | - |
| slice26代表 | `proofs::replay_class_payload24_outcomes::accepted` | Pass | 0 | 1 | 137.7757s / 137.7757s | 184.638204s | - |
| slice27代表 | `trailing::outcomes::p03_t00::first_accepted` | Pass | 0 | 1 | 75.58884s / 75.58884s | 122.340547s | - |
| slice28代表 | `trailing::outcomes::p04_t00::first_bad_checksum` | Pass | 0 | 1 | 27.136854s / 27.136854s | 73.662528s | - |
| slice29代表 | `trailing::outcomes::p05_t00::first_bad_checksum` | Pass | 0 | 1 | 30.360365s / 30.360365s | 76.602845s | - |
| slice30代表 | `trailing::outcomes::p06_t00::first_bad_checksum` | Pass | 0 | 1 | 33.891396s / 33.891396s | 85.927866s | - |
| slice31代表 | `trailing::outcomes::p07_t00::first_bad_checksum` | Pass | 0 | 1 | 30.89423s / 30.89423s | 80.936671s | - |
| slice32代表 | `trailing::outcomes::p08_t00::first_bad_checksum` | Pass | 0 | 1 | 31.296436s / 31.296436s | 81.442161s | - |
| slice33代表 | `trailing::outcomes::p09_t00::first_bad_checksum` | Pass | 0 | 1 | 32.376045s / 32.376045s | 78.304516s | - |
| slice34代表 | `trailing::outcomes::p10_t00::first_bad_checksum` | Pass | 0 | 1 | 32.96002s / 32.96002s | 78.886809s | - |

未完走があった lane は Required or NotRun と cause 分類へ残し、achieved coverage や Pass に数えない方針である。

## mutation / revert

mutation は `crates/synvelis-gateway/src/journal.rs` の first-frame wire inspection order を一時的に逆転し、sequence gap を checksum mismatch より先に返す変異を使った。恒久 production 変更ではなく、最終 diff には残っていない。mutation diff は `slice35-crc-priority-mutation.diff`、ledger entry は `M-SV659-GATEWAY-CRC-PRIORITY-SLICE35` である。

| lane | 結果 | 検出/再確認 |
| --- | --- | --- |
| mutant native `mise run test-formal` | exit 101 / Fail | `payload00_classification_and_nonempty_prefix` 等の native oracle 結果を `slice35-mutation-native.log.gz` に記録 |
| mutant Kani `trailing::outcomes::p11_t00::first_bad_checksum` | exit 1 / failed | 1 failed checks、VT 32.97909s、raw log に反例を記録 |
| byte-exact revert | Pass | baseline/revert SHA256 の一致と `git diff` exit を `slice35-mutation-native.log.gz` に記録。revert SHA256 は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC` |
| post-revert native `mise run test-formal` | exit 0 / Pass | 同一 native lane の再実行 |
| post-revert Kani 同 child | exit 0 / passed | 0 failed checks、VT 34.459393s |

mutant SHA256 は `CD0149C9F0BAB72A36790F1A88C42F547889AE2B7CE16EE63C69A1E8A49CBEDA` だった。mutation ledger verdict は `killed` であり、両 lane が検出し、byte-exact revert 後の両 lane が再 Pass した場合にだけ `killed` とする条件を使う。

## Windows OS-L1 native/package 検証

| lane | verdict | exit | 分類 | 証跡 |
| --- | --- | ---: | --- | --- |
| `mise run fmt-check` | NotRun | 1 | InfrastructureFailure。Windows os error 206 の場合は runner 自体が起動できない環境制約であり、proof failure や product failure ではない | `slice35-native.log.gz` |
| `mise exec -- cargo fmt -p synvelis-gateway -- --check` | Pass | 0 | 補助証拠（canonical = mise） | `slice35-native.log.gz` |
| `mise run check synvelis-gateway` | Pass | 0 | OS-L1 | `slice35-native.log.gz` |
| `mise run lint synvelis-gateway` | Pass | 0 | OS-L1 | `slice35-native.log.gz` |
| `mise run test synvelis-gateway` | Pass | 0 | OS-L1 | `slice35-native.log.gz` |
| `mise run test-formal` | Pass | 0 | OS-L1。gateway formal journal 63件、recording formal journal 16件 | `slice35-native.log.gz` |
| `mise exec -- prek run --all-files` | Pass | 0 | staged-file hygiene / actionlint | `slice35-prek.log.gz` |

## coverage accounting と残り系列

`slice35-coverage-audit.json` の merge accounting は actual verdict に従う。全9件 Pass の場合は505行・183 Pass / 322 Required or NotRun / 0 Fail で、short-tail Required/NotRun は239件、T別内訳は T00=11、T01=22、T02=23、T03=22、T04=20、T05=20、T06=19、T07=17、T08=6、T09=16、T10=15、T11=14、T12=13、T13=12、T14=9、T15=0 である。途中結果や未完走がある場合は、この期待値を達成済み coverage とみなさない。

T=15 系列（P00〜P09）は slice34 で完結した。次の選定規則拡張案は、T=0 を P11→P22 へ昇順継続し、T=8 は P16 を閉めた後に P05→P00 の下側 residual を降順で閉じ、解放された第3枠は T=14 上限境界系列へ移して P09→P00 へ降順継続する形である。T=14 完了後に同じ boundary-descending rule を T=13 以降へ拡張するか、cost 上の blocker が出た時点で header_without_crc / second_complete parent へ振り替えるかは、slice35 の実測を見て Coordinator が freeze する。slice35 は short-tail 以外の parent を対象にしていない。

## pstack Verification 分類

- Runtime Verification: 実行結果は Windows OS-L1 native/package 検証の表どおりである。`fmt-check` が Windows os error 206 で失敗した場合は InfrastructureFailure であり、`cargo fmt -p synvelis-gateway -- --check` の補助証拠と混同しない。
- Formal Verification: 新規9 outcome shard、len00〜19、先頭ヘッダー拒否、先頭フレーム不足、K-GJ-02、K-GJ-03、class outcome 代表、slice20〜34代表を selective に実走した。個々の lane verdict は上の表どおりであり、未完走は Pass に数えない。
- Mutation Verification: mutation ledger verdict と native/Kani の検出、byte-exact revert、post-revert 再実行の結果は mutation / revert 節のとおりである。
- session-subagent: NotRun。本 task は Orca worker の sub-dispatch 禁止であり、pstack セッション内 subagent による独立検証は実行しなかった。Verification 分類は本 worker が収集した runner JSON、raw log、ledger、process monitor の直接証拠に基づく。

## ローカル検証と統合検証

この report の mise/native/selective Kani/mutation 結果はローカル検証であり、merge 後の main 統合受入ではない。`ci.yml` は `workflow_dispatch` 専用で push/PR trigger がなく、user directive により手動 dispatch を routine gate にしないため、worker branch CI は NotRun とする。main での統合検証は merge 後の Daily CI が担う。PR 本文にも同じ区別を記録する。

## 残件

- K-GJ-01 全域は Required / NotRun。今回の保証は3 parent 分の固定長 short-tail outcome shard と regression representative に限られる。
- 44 byte超、cap 近傍の有効 payload、file/FS/recovery、Authorization/Recovery、製品全体は保証範囲外。
- 全域 Sync Commit は K-GJ-01 が全域 Pass するまで更新しない。
- docs index（`docs/**/README.md`）は worker lease 外であり、Coordinator が統合時に整備する。

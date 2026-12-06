# slice34 evidence report — K-GJ-01 gateway replay proof decomposition

## 概要

slice34 では、fixed-length short-tail の3 parent `trailing::p10::t00`、`trailing::p15::t08`、`trailing::p00::t15` を、既存 `short_tail_outcomes!` macro を再利用して first outcome shard へ coverage-preserving に分解した。新規9 shard はすべて Required / Pass であり、Verification Time 300秒以内、failed checks 0、exit 0、`VERIFICATION:- SUCCESSFUL` を満たす。K-GJ-01 全域、44 byte超、cap 近傍、file/FS/recovery、Authorization/Recovery、全域 Sync Commit はこの slice の保証範囲外であり、Required / NotRun のままである。

coverage accounting は、slice33 の493行から親3行を外した490行へ子9行を加え、499行・174 Pass / 325 Required or NotRun / 0 Fail である。親行と子行の二重計上はない。`trailing::p00::t15` の3 child がすべて Pass したため、T=15 系列（P00〜P09）の分解完了を宣言する。この系列完了は K-GJ-01 全域 Pass を意味しない。詳細は `slice34-coverage-audit.json` と `slice34-matrix.tsv` を参照する。

## target freeze と main 追従

proof code 変更前に `slice34-target-audit.json` へ exact shard ID を freeze した。対象は次の通りである。

- `trailing::p10::t00`（n=30、P=10、T=0）→ `trailing::outcomes::p10_t00::*`
- `trailing::p15::t08`（n=43、P=15、T=8）→ `trailing::outcomes::p15_t08::*`
- `trailing::p00::t15`（n=35、P=0、T=15）→ `trailing::outcomes::p00_t15::*`

いずれも source matrix で Required / NotRun の trailing parent であり、slice19〜33 の replacement matrix と既存 outcome macro invocation に存在しなかった。T < 16 では受理後に第2ヘッダーへ到達しない。完全な先頭フレームについて、格納 checksum S、独立 CRC C、wire seq s に対し、S ≠ C、S = C かつ s ≠ 0、S = C かつ s = 0 の3領域は排他的かつ網羅的である。受理時は T=0 なら `CleanEnd`、T>0 なら `TornTail` で停止する。

dispatch 時の `origin/main` は `04162dc291e07648432edf869f9e0f04e4eabb97` であり、report 作成前の最終 fetch でも同じ SHA のままだった。したがって main drift と target 無効化はなく、proof lane は同一の base 上で実行された。proof 対象ファイルの hash は ledger metadata、最終 fetch 記録は `slice34-main-followup.txt` にある。

## 実行環境と Pass 判定

Kani は WSL2 Ubuntu、Kani 0.68.0、CBMC 6.11.0 で実行した。すべての selective lane は `KANI_JOBS=1` で直列であり、audio-lens#274、他の Kani slice、手動 CBMC と同時実行していない。実行前の WSL memory 観測では available memory は約30 GiB で、31 GiB 級の競合 process はなかった。記録は `slice34-wsl-precheck.txt` を参照する。

子 shard を Pass と記録した条件は、exit 0、runner verdict pass、failed checks 0、raw output の `VERIFICATION:- SUCCESSFUL`、Kani Verification Time 300秒以内、かつ少なくとも1件の harness match である。zero match、timeout、inconclusive、external stop、OOM、unwinding failure は Pass にしていない。runner/shell wall-clock には compile/loading を含むため Verification Time と混同しない。

resource saturation は `.process.jsonl.gz` に1秒間隔で記録した。新規・回帰 lane の最大 sampled tree RSS は `slice34-slice26-representative` の 6,201,144 KiB、最大 sampled CBMC RSS は同じ lane の 3,696,044 KiB であった。これらは sampling peak であり、true instantaneous peak の下界である。外部 process や compile lock だけから性能因果は主張しない。

## 新規 parent batch

| parent context | verdict | exit | harness | Verification Time 合計 / 最大 | shell wall | sampled tree / CBMC peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `p10-t00` | Pass | 0 | 3 | 136.506737s / 74.82702s | 200.875687s | 3,719,908 / 2,186,260 KiB |
| `p15-t08` | Pass | 0 | 3 | 167.374987s / 91.30959s | 224.353588s | 4,556,584 / 2,337,568 KiB |
| `p00-t15` | Pass | 0 | 3 | 64.394866s / 22.067131s | 152.089087s | 2,051,256 / 833,616 KiB |

### child shard の Verification Time

| parent | child | verdict | Verification Time |
| --- | --- | --- | ---: |
| p10-t00 | `first_accepted` | Pass | 74.82702s |
| p10-t00 | `first_sequence_gap` | Pass | 32.35187s |
| p10-t00 | `first_bad_checksum` | Pass | 29.327847s |
| p15-t08 | `first_accepted` | Pass | 91.30959s |
| p15-t08 | `first_sequence_gap` | Pass | 38.744217s |
| p15-t08 | `first_bad_checksum` | Pass | 37.32118s |
| p00-t15 | `first_accepted` | Pass | 22.067131s |
| p00-t15 | `first_sequence_gap` | Pass | 21.40344s |
| p00-t15 | `first_bad_checksum` | Pass | 20.924295s |

Verification Time は payload 長・停止位置・symbolic byte 数だけから一意に因果を断定できるものではない。ここでは因果を主張せず実測値だけを記録する。

## regression lanes

| lane | filter | verdict | exit | harness | VT max / sum | shell wall | cause |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| len00〜09 | `replay_exact_len0` | Pass | 0 | 10 | 0.47318s / 4.411049s | 65.826305s | - |
| len10〜19 | `replay_exact_len1` | Pass | 0 | 10 | 24.563126s / 98.615232s | 162.999549s | - |
| 先頭ヘッダー拒否 | `replay_partition_bad_header_bounded` | Pass | 0 | 1 | 10.517522s / 10.517522s | 56.406644s | - |
| 先頭フレーム不足 | `replay_partition_incomplete_first_frame_bounded` | Pass | 0 | 1 | 11.371924s / 11.371924s | 57.255822s | - |
| K-GJ-02 | `encode_replay_roundtrip_bounded` | Pass | 0 | 1 | 35.6633s / 35.6633s | 83.115757s | - |
| K-GJ-03 | `nonzero_seq_is_gap_bounded` | Pass | 0 | 1 | 25.240154s / 25.240154s | 71.401289s | - |
| class outcome 代表 | `proofs::replay_class_payload00_outcomes::bad_checksum` | Pass | 0 | 1 | 26.460548s / 26.460548s | 72.923286s | - |
| slice20代表 | `trailing::outcomes::p20_t04::first_bad_checksum` | Pass | 0 | 1 | 42.674194s / 42.674194s | 89.283663s | - |
| slice21代表 | `trailing::outcomes::p00_t16::accepted_declared_length` | Pass | 0 | 1 | 44.74087s / 44.74087s | 92.66161s | - |
| slice22代表 | `trailing::outcomes::p01_t17::accepted_bad_version` | Pass | 0 | 1 | 81.26741s / 81.26741s | 129.300195s | - |
| slice23代表 | `trailing::outcomes::p05_t07::first_sequence_gap` | Pass | 0 | 1 | 28.223616s / 28.223616s | 74.507982s | - |
| slice24代表 | `trailing::outcomes::p01_t00::first_bad_checksum` | Pass | 0 | 1 | 27.453932s / 27.453932s | 74.506327s | - |
| slice25代表 | `trailing::outcomes::p02_t00::first_accepted` | Pass | 0 | 1 | 67.31735s / 67.31735s | 116.897501s | - |
| slice26代表 | `proofs::replay_class_payload24_outcomes::accepted` | Pass | 0 | 1 | 137.19788s / 137.19788s | 184.882454s | - |
| slice27代表 | `trailing::outcomes::p03_t00::first_accepted` | Pass | 0 | 1 | 74.892075s / 74.892075s | 121.084319s | - |
| slice28代表 | `trailing::outcomes::p04_t00::first_bad_checksum` | Pass | 0 | 1 | 27.036577s / 27.036577s | 72.949362s | - |
| slice29代表 | `trailing::outcomes::p05_t00::first_bad_checksum` | Pass | 0 | 1 | 29.521832s / 29.521832s | 75.441111s | - |
| slice30代表 | `trailing::outcomes::p06_t00::first_bad_checksum` | Pass | 0 | 1 | 29.686922s / 29.686922s | 75.423933s | - |
| slice31代表 | `trailing::outcomes::p07_t00::first_bad_checksum` | Pass | 0 | 1 | 31.403652s / 31.403652s | 78.99236s | - |
| slice32代表 | `trailing::outcomes::p08_t00::first_bad_checksum` | Pass | 0 | 1 | 31.279034s / 31.279034s | 77.232437s | - |
| slice33代表 | `trailing::outcomes::p09_t00::first_bad_checksum` | Pass | 0 | 1 | 33.46641s / 33.46641s | 87.599075s | - |

未完走があった lane は Required or NotRun と cause 分類へ残し、achieved coverage や Pass に数えない方針である。

## mutation / revert

mutation は `crates/synvelis-gateway/src/journal.rs` の first-frame wire inspection order を一時的に逆転し、sequence gap を checksum mismatch より先に返す変異を使った。恒久 production 変更ではなく、最終 diff には残っていない。mutation diff は `slice34-crc-priority-mutation.diff`、ledger entry は `M-SV659-GATEWAY-CRC-PRIORITY-SLICE34` である。

| lane | 結果 | 検出/再確認 |
| --- | --- | --- |
| mutant native `mise run test-formal` | exit 101 / Fail | `payload00_classification_and_nonempty_prefix` が fail した結果を `slice34-mutation-native.log.gz` に記録 |
| mutant Kani `trailing::outcomes::p00_t15::first_bad_checksum` | exit 1 / failed | 1 failed checks、VT 20.845901s、raw log に反例を記録 |
| byte-exact revert | Pass | baseline/revert SHA256 の一致と `git diff` exit を `slice34-mutation-native.log.gz` に記録。revert SHA256 は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC` |
| post-revert native `mise run test-formal` | exit 0 / Pass | 同一 native lane の再実行。gateway 63件、recording formal journal 16件 |
| post-revert Kani 同 child | exit 0 / passed | 0 failed checks、VT 22.536121s |

mutant SHA256 は `CD0149C9F0BAB72A36790F1A88C42F547889AE2B7CE16EE63C69A1E8A49CBEDA` だった。mutation ledger verdict は `killed` であり、両 lane が検出し、byte-exact revert 後の両 lane が再 Pass した場合にだけ `killed` とする条件を使う。

## Windows OS-L1 native/package 検証

| lane | verdict | exit | 分類 | 証跡 |
| --- | --- | ---: | --- | --- |
| `mise run fmt-check` | NotRun | 1 | InfrastructureFailure。Windows os error 206 の場合は runner 自体が起動できない環境制約であり、proof failure や product failure ではない | `slice34-native.log.gz` |
| `mise exec -- cargo fmt -p synvelis-gateway -- --check` | Pass | 0 | 補助証拠（canonical = mise） | `slice34-native.log.gz` |
| `mise run check synvelis-gateway` | Pass | 0 | OS-L1 | `slice34-native.log.gz` |
| `mise run lint synvelis-gateway` | Pass | 0 | OS-L1 | `slice34-native.log.gz` |
| `mise run test synvelis-gateway` | Pass | 0 | OS-L1 | `slice34-native.log.gz` |
| `mise run test-formal` | Pass | 0 | OS-L1。gateway formal journal 63件、recording formal journal 16件 | `slice34-native.log.gz` |
| `mise exec -- prek run --all-files` | Pass | 0 | staged-file hygiene / actionlint | `slice34-prek.log.gz` |

## coverage accounting と残り系列

`slice34-coverage-audit.json` の merge accounting は499行・174 Pass / 325 Required or NotRun / 0 Fail で、`coverage_accounting_valid` は true である。T=15 系列完了後の short-tail Required/NotRun は242件で、T別内訳は T00=12、T01=22、T02=23、T03=22、T04=20、T05=20、T06=19、T07=17、T08=7、T09=16、T10=15、T11=14、T12=13、T13=12、T14=10、T15=0 である。

次 slice の選定規則拡張案は、T=0 を P11→P22 へ継続し、T=8 を P16 まで進めた後に P05→P00 の下側残余を降順で閉じることである。解放された第3枠は T=14 上限境界系列へ移し、既分解の `trailing::p10::t14` から `trailing::p09::t14` へ降順に継続する。slice34 ではこの拡張を実行していない。

## pstack Verification 分類

- Runtime Verification: 実行結果は Windows OS-L1 native/package 検証の表どおりである。`fmt-check` が Windows os error 206 で失敗した場合は InfrastructureFailure であり、`cargo fmt -p synvelis-gateway -- --check` の補助証拠と混同しない。
- Formal Verification: 新規9 outcome shard、len00〜19、先頭ヘッダー拒否、先頭フレーム不足、K-GJ-02、K-GJ-03、class outcome 代表、slice20〜33代表を selective に実走した。個々の lane verdict は上の表どおりであり、未完走は Pass に数えない。
- Mutation Verification: mutation ledger verdict と native/Kani の検出、byte-exact revert、post-revert 再実行の結果は mutation / revert 節のとおりである。
- session-subagent: NotRun。本 task は Orca worker の sub-dispatch 禁止であり、pstack セッション内 subagent による独立検証は実行しなかった。Verification 分類は本 worker が収集した runner JSON、raw log、ledger、process monitor の直接証拠に基づく。

## ローカル検証と統合検証

この report の mise/native/selective Kani/mutation 結果はローカル検証であり、merge 後の main 統合受入ではない。`ci.yml` は `workflow_dispatch` 専用で push/PR trigger がなく、user directive により手動 dispatch を routine gate にしないため、worker branch CI は NotRun とする。main での統合検証は merge 後の Daily CI が担う。PR 本文にも同じ区別を記録する。

## 残件

- K-GJ-01 全域は Required / NotRun。今回の保証は3 parent 分の固定長 short-tail outcome shard と regression representative に限られる。
- 44 byte超、cap 近傍の有効 payload、file/FS/recovery、Authorization/Recovery、製品全体は保証範囲外。
- 全域 Sync Commit は K-GJ-01 が全域 Pass するまで更新しない。
- docs index（`docs/**/README.md`）は worker lease 外であり、Coordinator が統合時に整備する。

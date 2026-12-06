# slice36 evidence report — K-GJ-01 gateway replay proof decomposition

## 概要

slice36 では、fixed-length short-tail の3 parent `trailing::p12::t00`、`trailing::p05::t08`、`trailing::p08::t14` を、既存 `short_tail_outcomes!` macro を再利用して first outcome shard へ coverage-preserving に分解した。新規9 shard の verdict は `slice36-matrix.tsv` の actual verdictどおりであり、未完走は Pass や achieved coverage に数えていない。K-GJ-01 全域、44 byte超、cap 近傍、file/FS/recovery、Authorization/Recovery、全域 Sync Commit はこの slice の保証範囲外であり、Required / NotRun のままである。

coverage accounting は、slice35 の505行から親3行を外した502行へ子9行を加え、511行・191 Pass / 320 Required or NotRun / 0 Fail である。親行と子行の二重計上はない。詳細は `slice36-coverage-audit.json` と `slice36-matrix.tsv` を参照する。T=15 系列（P00〜P09）は slice34 で完結済みであり、slice36 で新たに完了させる系列ではない。`trailing::p12::t00` が Pass 側へ移っても T=0 には P13〜P22 が残り、`trailing::p05::t08` が Pass 側へ移っても T=8 には P00〜P04 が残り、`trailing::p08::t14` が Pass 側へ移っても T=14 には P00〜P07 が残るため、いずれの系列も完了宣言しない。

## target freeze と main 追従

proof code 変更前に `slice36-target-audit.json` へ exact shard ID を freeze した。対象は次の通りである。

- `trailing::p12::t00`（n=32、P=12、T=0）→ `trailing::outcomes::p12_t00::*`
- `trailing::p05::t08`（n=33、P=5、T=8）→ `trailing::outcomes::p05_t08::*`
- `trailing::p08::t14`（n=42、P=8、T=14）→ `trailing::outcomes::p08_t14::*`

いずれも source matrix で Required / NotRun の trailing parent であり、slice19〜35 の replacement matrix と既存 outcome macro invocation に存在しなかった。T < 16 では受理後に第2ヘッダーへ到達しない。完全な先頭フレームについて、格納 checksum S、独立 CRC C、wire seq s に対し、S ≠ C、S = C かつ s ≠ 0、S = C かつ s = 0 の3領域は排他的かつ網羅的である。受理時は T=0 なら `CleanEnd`、T>0 なら `TornTail` で停止する。

dispatch 時の `origin/main` は `48266559c79dc9d3c70eb74dcbff338d4b256a16` だった。最終 fetch では `a26dff2fc0f9ee94ec39bfe344ff702e374ca57f` へ進み、TIM-04 の project/player/render/app・関連 docs/evidence を取り込んだが、formal journal、`journal.rs`、slice36 docs/evidence への変更はなかった。したがって target freeze の無効化はない。proof lane は drift 前 base で実行したため、`a83479559b05b3596395ddcbbee404799eee709a` への fast-followup 後に `trailing::outcomes::p12_t00::first_bad_checksum` の selective Kani smoke と Windows native/prek を再実行し、post-drift compile/verification を確認した。その後の `a26dff2fc0f9ee94ec39bfe344ff702e374ca57f` は app 側変更であり、gateway の依存方向へ入らない。proof 対象ファイルの hash は ledger metadata、最終 fetch 記録は `slice36-main-followup.txt` にある。

## 実行環境と Pass 判定

Kani は WSL2 Ubuntu、Kani 0.68.0、CBMC 6.11.0 で実行した。すべての selective lane は `KANI_JOBS=1` で直列であり、audio-lens#274、他の Kani slice、手動 CBMC と同時実行していない。実行前の WSL memory 観測では available memory は約30 GiB で、31 GiB 級の競合 process はなかった。記録は `slice36-wsl-precheck.txt` を参照する。

子 shard を Pass と記録した条件は、exit 0、runner verdict pass、failed checks 0、raw output の `VERIFICATION:- SUCCESSFUL`、Kani Verification Time 300秒以内、かつ少なくとも1件の harness match である。zero match、timeout、inconclusive、external stop、OOM、unwinding failure は Pass にしていない。runner/shell wall-clock には compile/loading を含むため Verification Time と混同しない。

resource saturation は `.process.jsonl.gz` に1秒間隔で記録した。全 lane の最大 sampled tree RSS は `slice36-slice26-representative` の 7,377,484 KiB、最大 sampled CBMC RSS は `slice36-slice26-representative` の 3,726,392 KiB であった。これらは sampling peak であり、true instantaneous peak の下界である。外部 process や compile lock だけから性能因果は主張しない。shell wall には compile/loading を含む。

## 新規 parent batch

| parent context | verdict | exit | harness | Verification Time 合計 / 最大 | shell wall | sampled tree / CBMC peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `p12-t00` | NotRun | 1 | 1 | - / - | 565.587504s | 2,132,800 / 2,120,772 KiB |
| `p05-t08` | Pass | 0 | 3 | 143.465752s / 75.92482s | 264.115666s | 3,504,652 / 1,803,464 KiB |
| `p08-t14` | Pass | 0 | 3 | 195.003032s / 95.358574s | 250.816064s | 4,095,372 / 2,018,416 KiB |

### child shard の Verification Time

| parent | child | verdict | Verification Time |
| --- | --- | --- | ---: |
| p12-t00 | `first_accepted` | NotRun | - |
| p05-t08 | `first_accepted` | Pass | 75.92482s |
| p05-t08 | `first_sequence_gap` | Pass | 33.714348s |
| p05-t08 | `first_bad_checksum` | Pass | 33.826584s |
| p08-t14 | `first_accepted` | Pass | 95.358574s |
| p08-t14 | `first_sequence_gap` | Pass | 67.32529s |
| p08-t14 | `first_bad_checksum` | Pass | 32.319168s |
| p12-t00-first-bad-checksum | `first_bad_checksum` | Pass | 38.87373s |
| p12-t00-first-sequence-gap | `first_sequence_gap` | Pass | 48.99834s |
| p12-t00-postmerge-first-bad-checksum | `first_bad_checksum` | Pass | 137.83394s |

Verification Time は payload 長・停止位置・symbolic byte 数だけから一意に因果を断定できるものではない。ここでは因果を主張せず実測値だけを記録する。

## regression lanes

| lane | filter | verdict | exit | harness | VT max / sum | shell wall | cause |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| len00〜09 | `replay_exact_len0` | Pass | 0 | 10 | 2.721467s / 12.906135s | 114.942451s | - |
| len10〜19 | `replay_exact_len1` | Pass | 0 | 10 | 172.48651s / 391.272281s | 551.401729s | - |
| 先頭ヘッダー拒否 | `replay_partition_bad_header_bounded` | Pass | 0 | 1 | 55.64564s / 55.64564s | 166.435004s | - |
| 先頭フレーム不足 | `replay_partition_incomplete_first_frame_bounded` | Pass | 0 | 1 | 66.418144s / 66.418144s | 270.318195s | - |
| K-GJ-02 | `encode_replay_roundtrip_bounded` | Pass | 0 | 1 | 48.643456s / 48.643456s | 335.543857s | - |
| K-GJ-03 | `nonzero_seq_is_gap_bounded` | Pass | 0 | 1 | 30.014812s / 30.014812s | 77.122877s | - |
| class outcome 代表 | `proofs::replay_class_payload00_outcomes::bad_checksum` | Pass | 0 | 1 | 67.35183s / 67.35183s | 186.872195s | - |
| slice20代表 | `trailing::outcomes::p20_t04::first_bad_checksum` | Pass | 0 | 1 | 253.01021s / 253.01021s | 445.128602s | - |
| slice21代表 | `trailing::outcomes::p00_t16::accepted_declared_length` | Pass | 0 | 1 | 104.4174s / 104.4174s | 319.724181s | - |
| slice22代表 | `trailing::outcomes::p01_t17::accepted_bad_version` | Pass | 0 | 1 | 116.76745s / 116.76745s | 185.98432s | - |
| slice23代表 | `trailing::outcomes::p05_t07::first_sequence_gap` | Pass | 0 | 1 | 30.184597s / 30.184597s | 80.257644s | - |
| slice24代表 | `trailing::outcomes::p01_t00::first_bad_checksum` | Pass | 0 | 1 | 27.648874s / 27.648874s | 74.322337s | - |
| slice25代表 | `trailing::outcomes::p02_t00::first_accepted` | Pass | 0 | 1 | 77.57806s / 77.57806s | 135.778843s | - |
| slice26代表 | `proofs::replay_class_payload24_outcomes::accepted` | Pass | 0 | 1 | 212.09836s / 212.09836s | 262.878425s | - |
| slice27代表 | `trailing::outcomes::p03_t00::first_accepted` | Pass | 0 | 1 | 87.22157s / 87.22157s | 148.8389s | - |
| slice28代表 | `trailing::outcomes::p04_t00::first_bad_checksum` | Pass | 0 | 1 | 31.578836s / 31.578836s | 87.134796s | - |
| slice29代表 | `trailing::outcomes::p05_t00::first_bad_checksum` | Pass | 0 | 1 | 36.929237s / 36.929237s | 129.049368s | - |
| slice30代表 | `trailing::outcomes::p06_t00::first_bad_checksum` | Pass | 0 | 1 | 36.28404s / 36.28404s | 86.060598s | - |
| slice31代表 | `trailing::outcomes::p07_t00::first_bad_checksum` | Pass | 0 | 1 | 110.40539s / 110.40539s | 160.878538s | - |
| slice32代表 | `trailing::outcomes::p08_t00::first_bad_checksum` | Pass | 0 | 1 | 163.63539s / 163.63539s | 543.970889s | - |
| slice33代表 | `trailing::outcomes::p09_t00::first_bad_checksum` | Pass | 0 | 1 | 35.005207s / 35.005207s | 93.171909s | - |
| slice34代表 | `trailing::outcomes::p10_t00::first_bad_checksum` | Pass | 0 | 1 | 41.808533s / 41.808533s | 88.229338s | - |
| slice35代表 | `trailing::outcomes::p11_t00::first_bad_checksum` | Pass | 0 | 1 | 39.515057s / 39.515057s | 134.48701s | - |

未完走があった lane は Required or NotRun と cause 分類へ残し、achieved coverage や Pass に数えない方針である。

## mutation / revert

mutation は `crates/synvelis-gateway/src/journal.rs` の first-frame wire inspection order を一時的に逆転し、sequence gap を checksum mismatch より先に返す変異を使った。恒久 production 変更ではなく、最終 diff には残っていない。mutation diff は `slice36-crc-priority-mutation.diff`、ledger entry は `M-SV659-GATEWAY-CRC-PRIORITY-SLICE36` である。

| lane | 結果 | 検出/再確認 |
| --- | --- | --- |
| mutant native `mise run test-formal` | exit 101 / Fail | `payload00_classification_and_nonempty_prefix` 等の native oracle 結果を `slice36-mutation-native.log.gz` に記録 |
| mutant Kani `trailing::outcomes::p12_t00::first_bad_checksum` | exit 1 / failed | 1 failed checks、VT 37.560734s、raw log に反例を記録 |
| byte-exact revert | Pass | baseline/revert SHA256 の一致と `git diff` exit を `slice36-mutation-native.log.gz` に記録。revert SHA256 は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC` |
| post-revert native `mise run test-formal` | exit 0 / Pass | 同一 native lane の再実行 |
| post-revert Kani 同 child | exit 0 / passed | 0 failed checks、VT 50.89838s |

mutant SHA256 は `CD0149C9F0BAB72A36790F1A88C42F547889AE2B7CE16EE63C69A1E8A49CBEDA` だった。mutation ledger verdict は `killed` であり、両 lane が検出し、byte-exact revert 後の両 lane が再 Pass した場合にだけ `killed` とする条件を使う。

## Windows OS-L1 native/package 検証

| lane | verdict | exit | 分類 | 証跡 |
| --- | --- | ---: | --- | --- |
| `mise run fmt-check` | NotRun | 1 | InfrastructureFailure。Windows os error 206 の場合は runner 自体が起動できない環境制約であり、proof failure や product failure ではない | `slice36-native.log.gz` |
| `mise exec -- cargo fmt -p synvelis-gateway -- --check` | Pass | 0 | 補助証拠（canonical = mise） | `slice36-native.log.gz` |
| `mise run check synvelis-gateway` | Pass | 0 | OS-L1 | `slice36-native.log.gz` |
| `mise run lint synvelis-gateway` | Pass | 0 | OS-L1 | `slice36-native.log.gz` |
| `mise run test synvelis-gateway` | Pass | 0 | OS-L1 | `slice36-native.log.gz` |
| `mise run test-formal` | Pass | 0 | OS-L1。gateway formal journal 63件、recording formal journal 16件 | `slice36-native.log.gz` |
| `mise exec -- prek run --all-files` | Pass | 0 | staged-file hygiene / actionlint | `slice36-prek.log.gz` |

## coverage accounting と残り系列

`slice36-coverage-audit.json` の merge accounting は actual verdict に従う。全9件 Pass の場合は511行・192 Pass / 319 Required or NotRun / 0 Fail で、short-tail Required/NotRun は236件、T別内訳は T00=10、T01=22、T02=23、T03=22、T04=20、T05=20、T06=19、T07=17、T08=5、T09=16、T10=15、T11=14、T12=13、T13=12、T14=8、T15=0 である。途中結果や未完走がある場合は、この期待値を達成済み coverage とみなさない。

T=15 系列（P00〜P09）は slice34 で完結した。次の選定規則拡張案は、T=0 lane を P12→P22 へ昇順継続し、T=8 lane は P16 までの上端 residual を閉じた後に既分解 block P06〜P16 へ接続する向きで P05→P00 の下側 residual を降順で閉じ、T=14 lane は P10/P09 に続き P08→P00 へ降順継続する形である。T=14 完了後に同じ boundary-descending rule を T=13 以降へ拡張するか、cost 上の blocker が出た時点で header_without_crc / second_complete parent へ振り替えるかは、slice36 の実測を見て Coordinator が freeze する。slice36 は short-tail 以外の parent を対象にしていない。

## pstack Verification 分類

- Runtime Verification: 実行結果は Windows OS-L1 native/package 検証の表どおりである。`fmt-check` が Windows os error 206 で失敗した場合は InfrastructureFailure であり、`cargo fmt -p synvelis-gateway -- --check` の補助証拠と混同しない。
- Formal Verification: 新規9 outcome shard、len00〜19、先頭ヘッダー拒否、先頭フレーム不足、K-GJ-02、K-GJ-03、class outcome 代表、slice20〜35代表を selective に実走した。個々の lane verdict は上の表どおりであり、未完走は Pass に数えない。
- Mutation Verification: mutation ledger verdict と native/Kani の検出、byte-exact revert、post-revert 再実行の結果は mutation / revert 節のとおりである。
- session-subagent: NotRun。本 task は Orca worker の sub-dispatch 禁止であり、pstack セッション内 subagent による独立検証は実行しなかった。Verification 分類は本 worker が収集した runner JSON、raw log、ledger、process monitor の直接証拠に基づく。

## ローカル検証と統合検証

この report の mise/native/selective Kani/mutation 結果はローカル検証であり、merge 後の main 統合受入ではない。`ci.yml` は `workflow_dispatch` 専用で push/PR trigger がなく、user directive により手動 dispatch を routine gate にしないため、worker branch CI は NotRun とする。main での統合検証は merge 後の Daily CI が担う。PR 本文にも同じ区別を記録する。

## 残件

- K-GJ-01 全域は Required / NotRun。今回の保証は3 parent 分の固定長 short-tail outcome shard と regression representative に限られる。
- 44 byte超、cap 近傍の有効 payload、file/FS/recovery、Authorization/Recovery、製品全体は保証範囲外。
- 全域 Sync Commit は K-GJ-01 が全域 Pass するまで更新しない。
- docs index（`docs/**/README.md`）は worker lease 外であり、Coordinator が統合時に整備する。

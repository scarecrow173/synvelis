# sv715 rt_cache allocation 計測 flake 修正の検証記録

対象 Issue: `scarecrow173/synvelis#715`  
対象ブランチ: `fix/715-rt-cache-alloc-measurement`  
記録日: 2026-11-29 UTC  
OS/Arch: Windows 11 x86_64（MINGW64_NT-10.0-26300）  
Base SHA: `4d47829d38ffec027882b7ec05db4cae7b2df778`（最終検証前の `origin/main`）  
検証対象 SHA: `3e2dd2e38697bc42d8d6d39aae28e12fed736de5`

ローカル検証は変更範囲の検証であり、統合検証は merge 後の対象 SHA に対する必須 CI 結果が証拠である。docs index（`docs/**/README.md`）は編集していない。Coordinator が統合時に整備する。

## 変更境界

`rt_cache.rs` の計測を process-wide `stats_alloc` counter diff から `assert_no_alloc` の thread-local 測定窓へ置き換えた。測定窓内の allocation/deallocation は debug test binary で process abort になり、それが契約違反の失敗シグナルである。production code、RT 契約、test の skip/delete/retry は変更していない。

測定機構専用の dummy warm-up は置いていない。`assert_no_alloc` 1.1.2 では forbid counter の初回アクセス自体が counter 有効化前に行われるため、dummy window は測定精度を変えず、不要な workaround にしかならない。測定対象インスタンス自身の warm-up（slot ring を満たして drain し、初回アクセス系の遅延初期化を窓の外へ出す処理）は残している。測定窓には product allocation を隠すための retry も permitted allocation もない。


レビューでは測定機構専用 dummy window の扱いについて意見が分かれたが、`assert_no_alloc` 1.1.2 の source と ruviform `rt_contract.rs` の既存用法を確認し、測定精度へ効果のない workaround として残さない判断を行った。task の実装指針に dummy window の記述があったことは PR 本文で明示し、この判断を隠さない。

negative control では、測定対象 thread が `assert_no_alloc` 窓に入っている時間内に helper thread へ 4096 bytes 以上の Vec allocation/deallocation を行わせる。2 つの Barrier で helper の heap traffic が窓の時間内に入ることを保証し、測定対象 thread が失敗しないことを確認する。これは process-wide counter ではなく thread-local forbid counter が測定境界であることの直接証拠である。

## ローカル検証

| command | result | evidence |
| --- | --- | --- |
| `mise run fmt-check` | Fail（exit 1） | Windows ローカルでは `cargo fmt --all -- --check` が `ファイル名または拡張子が長すぎます。 (os error 206)` で起動失敗。rustfmt violation とは切り分ける。短い subst drive path からの実行でも同じ失敗だった。 |
| `mise exec -- cargo fmt --package synvelis-library -- --check` | Pass（exit 0） | 補助証拠（canonical = mise）。変更した Rust file を含む package scope。 |
| `mise run check synvelis-library` | Pass（exit 0） | canonical。 |
| `mise run lint synvelis-library` | Pass（exit 0） | canonical。warnings denied。 |
| `mise run test synvelis-library` | Pass（exit 0） | canonical。`rt_cache.rs` は 2 passed / 0 failed。 |
| `mise exec -- cargo test -p synvelis-library --test rt_cache -- --nocapture` × 10 | Pass（10/10） | 補助証拠（canonical = mise）。詳細は `rt_cache_10x.txt`。 |
| `mise exec rust@1.89.0 -- cargo test --locked -p synvelis-library --test rt_cache -- --nocapture` | Pass（exit 0） | 補助証拠（canonical = mise）。MSRV toolchain で対象 test 2/2 pass。workspace 全体の MSRV は CI lane で確認する。 |
| `mise exec -- prek run --all-files` | Pass（exit 0） | evidence 追記後の全ファイル hook で pass。 |

## branch CI

初回 evidence 作成時点では未実行（NotRun）。push 後に `ci.yml` を branch head で dispatch し、`msrv-verify` を含む結果、run URL、対象 SHA をここへ追記する。失敗した場合は product allocation と measurement noise を log で切り分ける。

## 受入条件の状態（ローカル evidence 時点）

| 受入条件 | 状態 | 根拠 |
| --- | --- | --- |
| allocation/deallocation assertion を対象 thread 以外の allocation を集計しない測定境界へ置き換える | Pass | `assert_no_alloc` thread-local 測定窓へ移行。negative control が他 thread heap traffic の非混入を確認。 |
| `RtEventQueue::try_emit` / `SuppressingSink` 経由 enqueue の zero allocation/deallocation 契約を弱めない | Pass | 測定窓内で queue insertion、stale drop、queue full drop を実行。retry/skip/delete なし。 |
| negative control または equivalent evidence | Pass | `rt_alloc_measurement_excludes_other_threads`。Barrier 同期した helper thread allocation/deallocation を窓の時間内に置く。 |
| Windows ローカル 10 連続 pass | Pass | `rt_cache_10x.txt` で 10/10 pass。 |
| branch CI `msrv-verify` | NotRun | push 後に確認。NotRun を Pass に転用しない。 |
| 実行コマンド、SHA、回数、CI run、Pass/Fail/NotRun を evidence へ記録 | Pass（CI 以外）/ NotRun（CI） | 本ファイル、`runs.jsonl`、`rt_cache_10x.txt`。CI 結果は未追記。 |

## 残件

- branch CI `msrv-verify` の確認。

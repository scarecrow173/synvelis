# sv#127 TIM-03 RT allocation oracle flake 調査報告

## 対象 evidence

- consumer-verify run `47084911327` / ruviform pin `f9985c4c28e57a499ebee5151b73ed1705ba24fc` / synvelis `d3d2347747c29eae86b863b5dfd8401ab57bafcf`。
- 初回 `verify-synvelis` job `144178559328`（2026-12-03T10:20:10Z–10:27:30Z）: `test-full` lane の `rt_process_boundary_hot_path_alloc_free` が `allocations: 4`, `deallocations: 0`, `bytes_allocated: 900` で失敗。
- 同一 run の rerun job `144245628230`（2026-12-03T12:17:57Z–12:25:26Z）: 同一 test が `test-full` lane と後続 `test-rt` lane の両方で成功。
- 保存 log: `consumer-verify-47084911327-attempt1-job144178559328.log`, `consumer-verify-47084911327-attempt1-verify-synvelis.log`, `consumer-verify-47084911327-rerun-job144245628230.log`。

## 再現計測

補助証拠（canonical ではなく direct cargo / direct test binary）:

| 条件 | コマンド | 結果 |
| --- | --- | --- |
| WSL Ubuntu / ci profile / lockfile 本来の ruviform `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7` | `cargo test -p synvelis-player --test tim03_process_boundary_rt --locked --profile ci` | 1/1 pass (`wsl/single-ci.log`) |
| WSL Ubuntu / ci profile / consumer-verify と同じ一時 pin `f9985c4c28e57a499ebee5151b73ed1705ba24fc` | 同左（manifest/lock は検証後に復元） | 20/20 pass (`wsl/f9985-repeat/`) |
| 同左の direct test binary | `target/ci/deps/tim03_process_boundary_rt-* --exact rt_process_boundary_hot_path_alloc_free --nocapture` | 100/100 pass (`wsl/f9985-binary100/`) |
| 同左 + quiet-window 修正版 | `cargo test -p synvelis-player --test tim03_process_boundary_rt --locked --profile ci` | 1/1 pass (`wsl/f9985-after-settle.log`) |
| WSL Ubuntu / ci profile / quiet-window 修正版 direct test binary | `target/ci/deps/tim03_process_boundary_rt-* --test-threads=1` を 200 回実行 | 200/200 pass (`verification/wsl-ubuntu-ci-direct-200-after-fix.log`) |

`f9985c4c` への pin は consumer-verify の `pin-ruviform-rev.mjs` で一時的に再現し、検証後に `Cargo.toml` / `Cargo.lock` / crate manifest を HEAD へ戻した。恒久 pin 変更はない。

## 切り分けた layer

ruviform pin `f9985c4c` の該当実装を読み、steady-state hot path では次を確認した。

- `ruviform-media-core::TransportScheduler::run_callback`: pending/receipt/fault ledger は construction 時に `Vec::with_capacity` で確保され、容量内 push / `remove(0)` のみ。`preflight` の `Vec::new` は non-RT API で、RT callback から呼ばれない。upstream にも `rt_run_callback_no_alloc` がある。
- `ruviform-plugin-core` の transport bridge (`calls_for_span`, `build_call_event_list`, `call_transport_info`, `chase_span_events`): caller-supplied bounded scratch と整数演算で、allocation path は見つからない。
- `ruviform-audio-plugin-bridge::PluginNode::process` / `CallSink`: control staging は non-RT、application は warm-up で消化される。event merge、ledger、endpoint call、report push は bounded scratch / bounded SPSC。pin 差分で追加された process outcome report も `rtrb` ring への non-allocating `try_push` であり、full 時は drop count 側へ倒れる。
- `ruviform-plugin-host` L0 endpoint: mirror check、activation gate、`catch_unwind`、bounded output silence。L1 IPC path はこの fixture では使用されない。
- `ruviform-audio::RtRuntime::process` / `ruviform-rt` snapshot/retire: arena・command/event/retire ring は construction 時確保。snapshot guard drop は retire ring へ送り、full 時は `mem::forget` の leak-on-full であって allocation ではない。
- `rtrb` based SPSC `Producer::try_push` / `Consumer::try_pop` は固定容量 ring で、hot path 内の grow allocation を持たない。

以上から、report された 4 allocations / 900 bytes が ruviform の steady-state scheduler、plugin delivery、L0 endpoint、typed graph runtime のいずれかで毎 callback 発生する恒久回帰であるとは確認できなかった。WSL でも `f9985c4c` pin で 120 回以上再現しなかった。

## 判定

現時点の実行証拠では、初回失敗は恒久な ruviform 回帰ではなく flaky な計測污染と判定する。`stats_alloc` は process-global counter であり、対象 thread だけを分離しない。最有力な pollution source は libtest controller thread の startup bookkeeping（並行実行管理の map/queue 等）である。libtest は test を別 thread で実行し、`cargo test --workspace` の `test-full` lane では process 生成直後のこの bookkeeping が、0.00 秒で終わる非常に短い measured window と scheduling 次第で重なり得る。初回失敗は binary 起動から failure まで約 3 ms で、rerun・WSL の pass と code/pin が同じであることも、この measurement artifact 説と一致する。ただし allocation backtrace は未取得なので、harness bookkeeping は確定根因ではなく最有力候補として扱う。

第一発生 layer を byte 単位で特定する backtrace は取れていない。否定できたのは上記の ruviform steady-state hot path layerであり、未解決範囲は libtest / Rust std harness startup bookkeeping の個別 allocation 内訳（4 allocations / 900 bytes の layout 分布）である。

## synvelis 側の最小修正

`crates/synvelis-player/tests/tim03_process_boundary_rt.rs` に、measured window へ入る前の quiet-window 判定を追加した。warm-up 完了後、process-wide allocation counter が 10 連続ミリ秒で変化しないことを最大 100 ms 待ち、落ち着かなければ measured window へ入らずに明示 failure とする。

これは oracle の成功条件を緩めない。measured window 内の断言は従来どおり `allocations == 0` かつ `deallocations == 0` であり、test harness や fixture の lazy initialization を counter から隠すのではなく、計測対象外の setup が終わってから Region を開始する境界を明確にする修正である。RT steady-state contract は変更しない。


## 修正後の検証

canonical lane は Windows で実行し、WSL の direct cargo / direct binary は補助証拠として区別した。

| 検証 | 結果 |
| --- | --- |
| `mise run fmt-check`（Windows） | exit 1。`cargo fmt --all -- --check` が format diff を出力する前に `ファイル名または拡張子が長すぎます。 (os error 206)` で停止した。この long worktree path に依存する tooling/environment failure と判断し、format pass とは扱わない（`verification/fmt-check-windows.log`）。 |
| 補助: 16 workspace package ごとの `cargo fmt -p <package> -- --check`（Windows） | 全 package exit 0 / pass（`verification/fmt-per-package.log`）。変更 file 自体の rustfmt も pass。 |
| `mise run check synvelis-player`（Windows） | exit 0 / pass（`verification/check-synvelis-player.log`）。 |
| `mise run lint synvelis-player`（Windows） | exit 0 / pass（`verification/lint-synvelis-player.log`）。 |
| `mise run test synvelis-player`（Windows） | exit 0 / pass。`rt_process_boundary_hot_path_alloc_free` も pass（`verification/test-synvelis-player.log`）。 |
| `mise run test-rt`（Windows） | exit 0 / pass。`rt_process_boundary_hot_path_alloc_free` を含む rt filter lane が pass（`verification/test-rt.log`）。 |
| `mise exec -- prek run --all-files`（Windows） | exit 0 / pass（`verification/prek-all-files.log`）。 |
| 補助: WSL Ubuntu ci profile direct binary 200 回 | 200/200 pass（`verification/wsl-ubuntu-ci-direct-200-after-fix.log`）。 |

## 残課題

- 4 allocations / 900 bytes の正確な allocation backtrace は未取得。必要なら upstream ではなく test harness 側で thread-aware allocation oracle（例: `assert_no_alloc` 型の thread-local gate）を導入する slice を検討する。ただしその場合も stats_alloc 対象を隠さず、thread 分離の意味論を contract として明示する必要がある。
- 恒久な ruviform production 修正が必要な evidence は現時点でない。ruviform 側 owner slice は起票していない。

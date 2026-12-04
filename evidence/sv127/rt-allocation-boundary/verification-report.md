# sv#127 TIM-03 RT allocation boundary 診断・検証報告

## 対象

- Branch: `fix/127-tim03-rt-allocation-boundary`
- Final validation base SHA: `ae70bc467ba8a7c9de0fdd59b39dabf67bf8a63f`（最終検証前に fast-forward した `origin/main`）
- Diagnostic baseline SHA: `6044333d07fd764f91067f11898892d8513236dd`（作業開始時 `origin/main`）
- Locked ruviform revision: `29ee79587b4c80327e7a6532722a7a519a976c52`
- 対象 test: `crates/synvelis-player/tests/tim03_process_boundary_rt.rs`
- 元の flake: consumer-verify run `47084911327` 初回 Ubuntu `test-full` で
  `rt_process_boundary_hot_path_alloc_free` が `allocations=4`,
  `deallocations=0`, `bytes_allocated=900`。rerun では Pass。詳細は
  `evidence/sv127/tim03-process-boundary-rt/investigation-report.md`。

## 診断方法

WSL Ubuntu（rustc 1.99.0）で、修正前の debug test binary
`target/debug/deps/tim03_process_boundary_rt-2361436235d01288` に対し、
`alloc_trace.c` を `LD_PRELOAD` し、malloc/calloc/realloc/aligned allocation の
size・tid・backtrace を採取した。frame は `addr2line -Cfipe` で symbolize した。
raw trace は 908 allocation-like events / 約 2 MB で、libtest controller thread
`tid=218199` と test body thread `tid=218200` に分かれていた。trace 全体は
サイズが大きいため commit せず、診断 source（`alloc_trace.c`）と attribution を
この報告へ残す。

`LD_PRELOAD` は Rust global allocator 経由だけでなく direct `System` allocator
や libc 由来の allocation も見る。一方、元の `stats_alloc` oracle が数えるのは
Rust global allocator 経由だけである。例えば `std::thread::Thread::new` の
handle は std 内で意図的に `System` allocator を使い、TLS 利用 allocator の
影響を避けるため、LD_PRELOAD には見えるが `stats_alloc` にはカウントされない。
この区別を frame attribution に適用した。

## allocation owner と初期化タイミング

test thread spawn 後、libtest controller thread が次の post-spawn bookkeeping を
実行する。trace の順序では、これらが test body 側 fixture allocation と並行し得る
spawn 直後 window に位置した。

| request size | owner / symbolized frame | 初期化タイミング | measured window 後の保持 |
| ---: | --- | --- | --- |
| 148 bytes | hashbrown `RawTable<(TestId, RunningTest)>` backing store。`HashMap::insert` → `test::run_tests` (`library/test/src/lib.rs:471`) | `concurrency > 1` branch で `run_test` が OS thread を spawn した直後の初回 insert | entry remove 後も table backing store は保持 |
| 608 bytes | `VecDeque<test::run_tests::TimeoutEntry>` backing store。`push_back` → `test::run_tests` (`lib.rs:472`) | 同じく spawn 直後の初回 push | entry remove/drop 後も backing store は保持 |
| 48 bytes | `Arc<std::sync::mpmc::context::Inner>`。`Context::new` (`std/src/sync/mpmc/context.rs`) | controller が最初に blocking `recv_timeout` へ入るとき（`lib.rs:479` 経路） | thread-local cached Context として保持 |
| 96 bytes | `Vec<std::sync::mpmc::waker::Entry>` backing store。`SyncWaker::register` / `selectors.push` (`std/src/sync/mpmc/waker.rs`) | 同じ最初の blocking receive で receiver registration が必要になったとき | unregister/remove 後も Vec capacity は保持 |
| **900 bytes** | `148+608+48+96` | 4 allocations / 900 bytes と一致 | いずれも即時 free されないため `deallocations=0` と一致 |

ゆえに、報告された 4 allocations / 900 bytes は ruviform/Synvelis の RT hot path
ではなく、libtest controller thread が test thread spawn 後に行う one-time
bookkeeping と blocking-channel initialization に所有者があると分類する。
`std::thread::Thread::new` など direct `System` allocation は LD_PRELOAD では
見えるが `stats_alloc` の 900 bytes には含めず、上記 4 件だけが global allocator
経由として一致した。

race は次で起きる。controller が OS thread 作成直後に deschedule されると、
quiet-window poll 中は allocation counter が静かなまま進み、test body が measured
window へ入った後で controller が再開して HashMap/VecDeque/Context/waker の初回
allocation を一度に実行できる。したがって process-wide counter の quiet window は
この race を構造的に排除できない。これは測定開始を遅らせる問題ではなく、
process-wide oracle が RT caller thread 以外の所有物を契約違反として誤分類する
境界問題である。

## 修正

`stats_alloc` process-wide Region をやめ、`assert_no_alloc` の thread-local gate で
`drive.process(256)` を 64 callback 測るようにした。この test では libtest の
test body thread が `RtRuntime::process` を同期的に実行する RT caller proxy であり、
測定対象はその caller thread が所有する hot path（input staging、scheduler、
CallSink partitioning、plugin process）である。libtest controller thread の
harness bookkeeping は RT audio callback の所有境界に入らないため測定対象外とする。

oracle の狭めではない根拠:

- 64 callback、loop wrap による 128+128 frame split、in-loop param delivery、
  legal call length assertion は変更していない。
- zero allocation / zero deallocation の契約は変更していない。違反時は
  `assert_no_alloc` が allocation/deallocation の両方で test binary を abort する。
- caller thread 上の検出能力は negative control
  `rt_alloc_oracle_detects_caller_thread_allocation` で固定した。intentional
  allocation を child test process で行い、parent は child の non-zero exit を
  確認する。direct child run は Windows exit 127、WSL exit 134 で、いずれも
  non-zero / abort だった（`verification/negative-control-child-*`）。
- 他 thread allocation を thread-local oracle が除外することは、既存の
  `crates/synvelis-library/tests/rt_cache.rs::rt_alloc_measurement_excludes_other_threads`
  にも同種の証拠がある。

`crates/synvelis-player/Cargo.toml` には Coordinator 許可済みの範囲拡張として
dev-dependency `assert_no_alloc = "1.1"` を 1 行追加した。`Cargo.lock` diff は
package version resolution の変更ではなく、既に lock 済みだった
`assert_no_alloc v1.1.2` への参照が `synvelis-player` dependency list に
1 行追加されただけである。

## 検証結果

canonical は Windows の mise lane。WSL direct cargo/direct binary は補助証拠。

| lane | OS / toolchain | command | exit | 結果 |
| --- | --- | --- | ---: | --- |
| canonical fmt | Windows / rustc 1.99.1 | `mise run fmt-check` | 1 | **Fail（環境制限）**。`cargo fmt --all -- --check` は format diff 以前に `ファイル名または拡張子が長すぎます。 (os error 206)` で停止（`verification/fmt-check.log`）。 |
| supplemental fmt | Windows / rustc 1.99.1 | `mise exec -- cargo fmt -p synvelis-player -- --check` | 0 | Pass（`verification/fmt-player.log`）。変更 Rust file の format を確認。 |
| canonical check | Windows / rustc 1.99.1 | `mise run check synvelis-player` | 0 | Pass（`verification/check-final.log`）。 |
| canonical lint | Windows / rustc 1.99.1 | `mise run lint synvelis-player` | 0 | Pass（`verification/lint-final.log`）。 |
| canonical package test | Windows / rustc 1.99.1 | `mise run test synvelis-player` | 0 | Pass（`verification/test-package-final.log`）。 |
| canonical targeted test | Windows / rustc 1.99.1 | `mise run test synvelis-player --test tim03_process_boundary_rt` | 0 | Pass。2/2 tests（`verification/targeted-final.log`）。 |
| canonical RT regression | Windows / rustc 1.99.1 | `mise run test-rt` | 0 | Pass。`tim03_process_boundary_rt` は 2/2 tests pass（`verification/test-rt-final.log`）。 |
| pre-commit hooks | Windows | `mise exec -- prek run --all-files` | 0 | Pass（`verification/prek-all-files.log`）。 |
| repeated targeted | Windows / rustc 1.99.1 | canonical targeted command ×20 | 20/20 exit 0 | Pass（`verification/targeted-repeat-windows.tsv`）。 |
| auxiliary targeted | WSL Ubuntu / rustc 1.99.0 | `cargo test --locked -p synvelis-player --test tim03_process_boundary_rt` | 0 | Pass。2/2 tests（`verification/wsl-targeted.log`）。canonical ではなく補助。 |
| repeated direct binary | WSL Ubuntu / rustc 1.99.0 | post-fix Linux binary `target/debug/deps/tim03_process_boundary_rt-766d15c800debc23` ×100 | 100/100 exit 0 | Pass（`verification/wsl-repeat-combined.log`, `run-wsl-repeat.sh`）。canonical ではなく補助。 |
| negative control direct child | Windows / rustc 1.99.1 | env `TIM03_RT_ORACLE_NEGATIVE_CONTROL=1` + exact test | 127 | Pass criterion（non-zero/abort）。 |
| negative control direct child | WSL Ubuntu / rustc 1.99.0 | 同左 | 134 | Pass criterion（SIGABRT）。 |

注: WSL repeat harness の初回内部実行では glob が stale な修正前 binary
`2361436235d01288` を選んだため、その run は証拠に採用せず破棄した。表の
100/100 は修正後 binary hash を明示した rerun である。

## NotRun / Unsupported

- `check-full` / `lint-full` / `test-full` / 3OS matrix: NotRun。worker contract に従い、
  変更範囲に比例した package lane と `test-rt` を実行した。merge 後 main SHA の
  必須 CI が統合検証証拠になる。
- macOS / native Linux canonical mise lane: NotRun。WSL direct cargo/direct binary は
  補助証拠であり canonical lane として扱わない。
- `mise run fmt-check` は Windows long-path environment の `os error 206` により
  Pass/Fail を format 内容へ帰属できない。package scoped rustfmt と prek で補足した。

## 残る監視と限界

- 今回の evidence は allocation owner を libtest controller bookkeeping と特定したが、
  byte layout は `repr(Rust)` 型に依存する。900 bytes の一致は trace 上の実測 request
  size と symbolized owner に基づくもので、rust-src の layout 保証には依存しない。
- thread-local oracle は `RtRuntime::process` を実行する caller thread の契約を測る。
  将来 runtime が audio work を別 worker thread へ移す設計になった場合、その worker
  thread が RT ownership boundary になるため、別途その thread を測る oracle が必要。
  現在の対象実装と test は同期的な caller-thread execution である。
- Ubuntu CI の初回 scheduling flake はこの修正で controller noise を caller-thread
  oracle から除外するが、merge 後 main SHA の consumer-verify / Daily CI で継続監視が必要。

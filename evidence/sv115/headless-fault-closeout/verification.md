# sv#115 headless fault closeout — verification evidence

## 対象

- branch: `test/115-headless-fault-closeout`
- merge base: latest main `597aef063d44863ebf9581f0a70b3f0363adc6c8`
- pinned ruviform: `543dced72218c93df510896a618024fe4eb80748`（`Cargo.lock`）
- lane: deterministic-backend headless Rust test
- OS: Windows

この evidence の Pass は stated lane に限定される。実 OS audio device、実 WASAPI callback、GUI、physical hardware、virtual endpoint EXT-L3、product acceptance を含意しない。

## 実測した oracle

| Case | Expected | Observed | Status |
| --- | --- | --- | --- |
| `rf628_backend_cancellation_failstop_verified_prefix` | cancel index で data callback skip（`frames=0`）、`Backend("cancelled")`、後続 pump が `StreamInvalidated`、consumer fail-stop、verified prefix `cancel_at * BLOCK`、commit/reload で `NothingCommitted` + recoverable | 2/2 focused test pass（`cargo test ... rf628_backend`、exit 0。補助証拠; canonical は下表） | Pass |
| `rf628_backend_queue_full_error_failstop_verified_prefix` | `Backend("queue_full")` を error callback で観測、backend queue full は internal SPSC queue full と別系統、consumer fail-stop、verified prefix `fault_at * BLOCK`、commit/reload で `NothingCommitted` + recoverable | 同上 | Pass |
| `device_error_callbacks_map_to_faults` | `Backend("cancelled")`/`Backend("queue_full")` が `FAULT_INPUT_DISCONTINUITY` へ写像される | `input_adapter.rs` に観測ケースを追加 | Pass |

## production error mapping

変更前は `DeviceError::Backend(_)` が未知 error として `FAULT_CONTRACT` に落ち、backend が報告した入力供給破綻を Synvelis 内部契約違反と混同していた。本 slice では input error-mapping boundary のみを修正し、`Backend("cancelled" | "queue_full")` を `FAULT_INPUT_DISCONTINUITY` に分類した。未知の `Backend(_)` は fail-closed の `FAULT_CONTRACT` のままである。internal SPSC queue full は引き続き `FAULT_QUEUE_FULL` であり、backend queue full とは別系統である。

## Runtime Verification

| Command | OS | exit | Result | Note |
| --- | --- | ---: | --- | --- |
| `mise run fmt-check` | Windows | 1 | Fail（初回） | worktree path 長による `os error 206`。pre-approved mirror worktree で再検証する |
| mirror `mise run fmt-check` | Windows | 0 | Pass | short-path mirror `C:\sv115fmt`（base `597aef06` + 本 diff を再適用）。implementation/commit は Dispatch worktree に残す |
| `mise run check synvelis-recording` | Windows | 0 | Pass | canonical |
| `mise run lint synvelis-recording` | Windows | 101 → 0 | Pass（再実行） | 初回は clippy `unnested_or_patterns`、次回は `needless_pass_by_value` で Fail。両方を修正し、最終再実行は exit 0 |
| `mise run test synvelis-recording` | Windows | 0 | Pass | canonical。全 recording tests を実行 |
| `mise run test-rt` | Windows | 0 | Pass | canonical。workspace の `rt_` filter tests |
| `mise exec -- prek run --files <変更ファイル>` | Windows | 0 | Pass | trailing whitespace/end-of-file/mixed-line/private-key 等の changed-file hooks |

## pstack Verification 分類

- Runtime Verification: 上表の canonical mise lane。`fmt-check` は os error 206 のため pre-approved mirror で Pass、ほかの mise lane は Dispatch worktree で Pass。
- Formal Verification: NotRun。形式検証モデル・証明器を対象とする変更ではないため。
- GUI-L2/EXT-L3/physical: NotRun/NotRequired。本 slice の対象外であり、headless Pass を転用しない。

## evidence reconciliation

`rcd-01-virtual-l1-oracle-case-matrix.md` と `rcd-01-virtual-l1-oracle-ledger.md` に、input drop/rate change/device loss/internal SPSC queue full、Punch/Loop/Arm/Monitor の既存 headless coverage を test名付きで転記した。backend queue full と internal queue full、stream cancellation と product-level user cancel は区別した。

## 残件

- product-level user cancel: NotRun/needs issue clarification。stream cancellation の Pass を転用しない。
- 任意の backend RT error 全般: NotRun。観測した語彙は `Backend("queue_full")` に限定する。
- Windows virtual endpoint EXT-L3、macOS/Linux L1 target-SHA CI、GUI、physical device、device-removal/eject: 後続 slice/gate。
- docs index: Coordinator が統合時に整備する。

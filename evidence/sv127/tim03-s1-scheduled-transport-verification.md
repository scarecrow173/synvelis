# TIM-03 S1 scheduled transport verification evidence

Issue: `scarecrow173/synvelis` `#127` / slice `tim03-s1-scheduled-transport`
Branch: `feat/127-tim03-s1-scheduled-transport`
OS/Arch: Windows / x86_64

## Baseline and dependency pins

| item | value |
| --- | --- |
| base / branch start | `05713cc45e6cf1afe1a2f3d25bb9eb94684fbc0c` |
| ruviform resolved revision | `437aaa8ab81a23c92915573dcd56c50fbb817899` |
| local rustc | `rustc 1.99.1 (58cf8f9c3 2026-10-13)` |
| MSRV rustc | `rustc 1.89.0 (29483883e 2025-08-04)` |
| evidence schema | `tim03-arbitrary-interior-scheduling/v1` |

`Cargo.toml`、`Cargo.lock`、ruviform pin、vendor copy はこの slice で変更していない。

## 判定律と scope 境界

- 対象は production commands-only scheduled transport seam。`control_apply_transport_scheduled` は half-open window-relative offset `[0, window_frames)` を受け、内部では epoch-scoped absolute `EngineFrame` へ materialize する。caller は absolute frame を入力へ再利用できない。
- legacy `control_apply_transport` は window-head compatibility path として残し、scheduled seam の wrapper にしていない。
- S1 は commands-only。`automation` / `musical_plan_install` optional field は surface shape として認識するが、`Some` の場合は typed `UnsupportedScheduledField` で reject する。
- `ScheduledControlAccepted` は upstream validation/commit evidence であり、per-item application proof ではない。terminal application は correlation echo を持つ ordinary receipt または typed rejection で判定する。
- TIM-03 scheduler/interior Exactness と out-of-process L1 PCM delivery/copy boundary は分離して判定する。production `ProcessOutcomeReport` の exact split は scheduler/interior partitioning evidence、PCM click position は independent click law oracle による L1 delivery evidenceである。
- fake/headless success、direct endpoint process API、caller-supplied `TransportInfo`、runner/plugin reported expected value、artifact absent/skip/ignored は production ABI Pass へ昇格しない。

## Real ABI matrix result

Canonical dedicated command:

```sh
mise run test synvelis-app --test tim03_l1_arbitrary_interior_scheduling -- --ignored --test-threads=1 --nocapture
```

実際の artifact-dependent run は format ごとに filter 付きで実行し、raw output を `lane-logs/test-tim03-s1-vst3.log` / `lane-logs/test-tim03-s1-clap.log` に保存した。

| format | rows | pass | unsupported | failed | evidence |
| --- | ---: | ---: | ---: | ---: | --- |
| VST3 | 35 | 29 | 6 | 0 | `tim03-s1-arbitrary-interior-scheduling/vst3.jsonl` |
| CLAP | 35 | 29 | 6 | 0 | `tim03-s1-arbitrary-interior-scheduling/clap.jsonl` |

全 70 rows で `fake_evidence_promoted=false`、`partial_staging_observed=false`、`late_quantization_observed=false`。重複/欠落/stale delivery も観測していない。

Pass に残るもの:

- same-due `[Stop, Seek, Play]` の exact receipt ordering。W128/B1 でも requested/applied frame は correlation 1/2/3 の順に同一 epoch/frame 385 で exact。
- valid interior `B=100` の independent click law と exact process split。例: W128/B100 は expected/observed click 932、observed physical split `100 + 28`。
- atomic negative rows、window-end/out-of-window rows、inactive-generation、group-too-large、control-drain-cap、drain-race late row。
- `schedule-late-W128-B1` は apply frame 385、callback start 512で root `ApplyInPast`、sibling `GroupAborted`、fabricated receipt なし。

## Tiny-edge Unsupported cells（Coordinator 判断）

Unsupported rows は VST3/CLAP 共通で次の 6 cells に限定される。

- `seek-single-W100-B1`, `seek-single-W100-B99`
- `seek-single-W128-B1`, `seek-single-W128-B127`
- `seek-single-W256-B1`, `seek-single-W256-B255`

意味内容: production implementation は契約どおり atomic schedule/receipt/process split を生成しているが、pinned ruviform `437aaa8a` の rf1071 lineage documentation が未解決と明示する out-of-process L1 PCM delivery/copy model は tiny-edge positive sub-`max_frames` split を独立 click position として表現できない。したがって Pass/Fail ではなく Unsupported。receipt exactness や process-length exactness を click oracle Pass の代替へ読み替えていない。

Measured quantization detail:

| cell | independent expected click | observed click | exact observed physical split | measured quantization |
| --- | ---: | ---: | --- | --- |
| W128/B1 | 833 | 832 | `1 + 127` at starts 384/385 | `B=1` は実効的に `B=0` / window head |
| W128/B127 | 959 | 960 | `127 + 1` at starts 384/511 | `B=W-1` は実効的に次 window head |
| W100/B99 | 875 | 876 | `99 + 1` at starts 300/399 | `B=W-1` は実効的に次 window head |
| W256/B255 | 1343 | 1344 | `255 + 1` at starts 768/1023 | `B=W-1` は実効的に次 window head |

activation warmup `Substituted(LatencyWarmup)` calls は split oracle から除外し、`Observed` production `ProcessOutcomeReport` のみを exact split evidence に使った。この量子化は VST3/CLAP 共通、fresh setup、反復 post-seek click で安定して再現した。

Upstream enhancement candidate: ruviform 側で sub-`max_frames` split positive support を検討する余地がある。Issue 起票は Coordinator が行う。Synvelis 側では upstream defect/duplicate implementation として隠さず、documented limitation として記録する。

## Canonical lanes

`lane-logs/summary.tsv` を最終 batch の machine summary、`lane-logs/runner.log` を batch transcript、`*.log` / `*.exit` を raw evidence とする。fmt 以外は全て exit 0。

| command | final exit | classification / notes |
| --- | ---: | --- |
| `mise run fmt-check`（Dispatch worktree） | 1 | Infrastructure failure: Windows Orca worktree path length dependency `os error 206`。file-level formatting verdict へ進まなかった。 |
| mirror `mise run fmt-check`（`G:\sv127fmt`） | 0 | Pass。pre-approved verification-only short-path mirror。HEAD/diff identity は `lane-logs/fmt-check-mirror-identity.txt`。 |
| `mise exec -- cargo fmt -p synvelis-player -p synvelis-app -- --check` | 0 | 補助証拠。canonical `fmt-check` の代替合格ではない。 |
| `mise exec -- rustfmt --edition 2024 --config skip_children=true --check ...` | 0 | changed Rust files scoped補助証拠。 |
| `mise run check synvelis-player` | 0 | Pass |
| `mise run check synvelis-app` | 0 | Pass |
| `mise run lint synvelis-player` | 0 | Pass |
| `mise run lint synvelis-app` | 0 | Pass |
| `mise run test synvelis-player` | 0 | Pass |
| `mise run test synvelis-app` | 0 | Pass |
| `mise run test synvelis-app --test tim03_l1_arbitrary_interior_scheduling -- --ignored --test-threads=1 --nocapture vst3_arbitrary_interior_scheduling` | 0 | Pass; 35 rows実走、ignored/skipではない |
| same / `clap_arbitrary_interior_scheduling` | 0 | Pass; 35 rows実走、ignored/skipではない |
| `mise run test-tim03-l1` | 0 | 非回帰 Pass |
| `mise run test-tim03-transport` | 0 | 非回帰 Pass |
| `mise run test-tim03-frame-boundary-matrix` | 0 | 非回帰 Pass |
| `mise run test-rt` | 0 | RT contract非回帰 Pass |
| `mise run check-headless-deps` | 0 | Pass |
| `mise run check-ruviform-rev` | 0 | lockfile-primary REV match |
| `mise run lint-actions` | 0 | Pass |
| `mise run test-msrv` | 0 | Rust 1.89 MSRV workspace tests Pass |
| `mise run test-tim03-stateful-boundary` | 0 | Pass（2 tests） |
| `mise run test-tim03-fault-isolation` | 0 | Pass（18 tests） |
| `mise run test-tim03-automation-frame-matrix` | 0 | Pass（2 tests） |
| `mise run test-tim03-capability-matrix` | 0 | Pass（2 tests） |
| `mise run test-tim03-loop-automation-coexistence` | 0 | Pass（2 tests） |
| `mise run test-tim03-instrument-transport` | 0 | Pass（2 tests） |
| `mise run test-tim03-production-transport` | 0 | Pass（4 tests） |
| `mise run test-pc-c4-l1` | 0 | Pass（real ABI binding / typed rejects / RT contract） |
| `mise exec -- prek run --all-files` | 0 | Pass。final raw output は `lane-logs/prek-all-files-final.log`。 |

## Completion-gate follow-up ledger

### Mandatory lane coverage

Completion gate で未記録だった 8 lanes はすべて Windows x86_64 の Dispatch worktree で実行し、exit 0 を `lane-logs/gate-summary.tsv` と各 `lane-logs/<lane>.log` / `.exit` に記録した。NotRun へ落とした lane はない。`test-pc-c4-l1` は historical sv101 artifact JSON を更新する副作用を持つため、実行後にそれら tracked file は HEAD の内容へ戻し、本 slice の evidence は lane log/exit code に限定した。

### driver.rs lease deviation

`crates/synvelis-player/src/driver.rs` の変更は `DispatchCycle` destructuring に `..` を足す 1 line だけである。`DispatchCycle` に `scheduled_control` fieldを追加したため、exhaustive destructuring が compile error になるのを防ぐ機械的な更新である。lease 外 file を触る前に Coordinator へ ask する必要があったが、事前 ask をしなかった process deviation として記録する。revert はせず、必要性と deviation を PR body に明記する。

### Local / integration verification boundary

本 evidence は local Windows x86_64 verification であり、merge 後 main SHA に対する必須 CI/integration verification の成功ではない。PR branch CI や merge後 main の結果を local Pass へ読み替えない。逆に local Pass は integration verification の代替としても扱わない。

### pstack Verification

- Runtime Verification: Pass for executable scope actually run。production VST3/CLAP S1 matrix、既存 TIM-03 lanes、今回追加した 8 mandatory lanes、player/app/RT/MSRV/headless lanesを実行した。tiny-edge 6 cells/format は Unsupported であり Pass へ転記しない。
- Formal Verification: NotRun / NotApplicable。Kani/Lean/model checking/proof artifact は追加していない。
- GUI-L2/EXT-L3/physical/macOS/Linux/3OS CI: NotRun。local headless/real-ABI evidence を転用しない。

## Runtime Verification / Formal Verification verdicts

| verification class | verdict | basis |
| --- | --- | --- |
| Runtime Verification | Pass for executable scope actually run, with declared Unsupported cells | production VST3/CLAP real ABI 70 rows、headless/unit/integration canonical lanes、RT/MSRV/headless dependency lanes。tiny-edge 6 cells/format は Unsupported であり Pass へ転記しない。`fmt-check` は Dispatch path では infrastructure failure、pre-approved mirror では exit 0。 |
| Formal Verification | NotApplicable / NotRun | 本 slice は executable runtime evidence の sliceであり、Kani/Lean/model checking/proof artifact を追加しない。formal passへ計上しない。 |

## Pass/Fail/NotRun/Unsupported/Blocked separation

- Pass: receipt exactness、same-due ordering、exact process lengths、middle interior PCM rows、atomic/negative rows、既存 TIM-03 lanes、player/app/RT/MSRV/headless lanes。
- Fail: 最終状態で未解決の product verification failure はない。
- NotRun: GUI/EXT-L3、macOS/Linux runtime、3OS CI、広い automation/musical-plan scheduling、crash/state/fault isolation、cross-kind ordering。
- Unsupported: 上記 tiny-edge positive PCM cells（rf1071 lineage documented limitation）および S1 typed-reject optional fields。
- Blocked: なし。Dispatch worktree の `fmt-check` は blocked ではなく InfrastructureFailure として分類し、file-level verdict は short-path mirror exit 0 で検証した。

## Raw evidence inventory

- `tim03-s1-canonical-verification.jsonl` — lane/matrix machine summary
- `tim03-s1-arbitrary-interior-scheduling/vst3.jsonl` — VST3 35 machine rows
- `tim03-s1-arbitrary-interior-scheduling/clap.jsonl` — CLAP 35 machine rows
- `lane-logs/test-tim03-s1-vst3.log` / `.exit` — VST3 dedicated canonical run
- `lane-logs/test-tim03-s1-clap.log` / `.exit` — CLAP dedicated canonical run
- `lane-logs/summary.tsv` / `runner.log` — final canonical lane batch
- `lane-logs/gate-summary.tsv` / `gate-runner.log` — completion-gate mandatory lane batch
- `lane-logs/fmt-check-mirror.log` / `.exit` / `fmt-check-mirror-identity.txt` — short-path mirror fmt evidence
- `lane-logs/*.log` / `*.exit` — check/lint/test/RT/MSRV/headless/actions/ruviform-rev and mandatory-lane raw evidence
- `lane-logs/fmt-package-check.*` / `fmt-scoped-check.*` — fmt infrastructure failureに対する補助 rustfmt evidence
- `worker-continuation-notes.md` — worker final note（途中診断メモではない）

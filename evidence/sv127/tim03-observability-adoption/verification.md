# TIM-03 observability adoption verification note

Windows x86_64 / Rust 1.99.1。対象は origin/main `dc932999f0a6c55d7b5a60a92be02afd26bef188` 取込後の working tree。ruviform resolved revision は `29ee79587b4c80327e7a6532722a7a519a976c52`。ローカル検証は変更範囲の検証であり、統合検証は merge 後 CI で行う。

## 観測結果

- process outcome: production control drain が rf#1129/#1133 provenanceを消費。両 ABI `error` は `Observed`/`ProcessStatus::Error`、VST3 `bad_time` は `Observed`/`Continue`/`TAIL_INFINITE` を実測。fallback `Continue` は成功に丸めていない。18/18 fault rows Pass。raw: `fault-isolation.jsonl`。
- detach receipt: pending `Unobserved(ReturnPending)`、foreign `Unknown(ForeignToken)`、retire/finalize は現行 ownership で `Failure(DestroyedBeforeReturn)`、reattach token distinct。query/finalize は非 RT control/lifecycle plane。raw: `stateful-boundary.jsonl`。
- matrix: `full-fault-matrix` Unsupported→Pass、`object-detach-receipt` Unsupported→Pass。各 ABI Pass5/Unsupported5/Unknown1/NotRun1。rf#1127 は pin 済みだが note-off release PCM は現行 fixture の測定窓外で Unsupported。
- RT: `mise run test-rt` は exit 0。outcome/receipt adoptionによる RT NoAlloc/NoBlock 後退は観測されなかった。
- 非 Claim: production scan/registry、same-window multi-event automation、same-instant duplicate、same-plugin simultaneous ordering、arbitrary interior transport command、GUI-L2/EXT-L3、macOS/Linux runtime、3OS CI、AudioLens cross-consumer、degradation/restart/recovery/UI policy。


## pstack Verification

- Runtime Verification: Pass（required runtime scope）。pstack GUI runtime drive は NotApplicable（本 slice は GUI/Native Dock ではなく headless production control/plugin ABI 境界）。canonical runtime evidence は、実 VST3/CLAP fixture binary・実 runner child process・production composition/control drain を使う `test-tim03-fault-isolation`、`test-tim03-stateful-boundary`、`test-tim03-capability-matrix`、`test-tim03-l1`、`test-tim03-transport`、`test-pc-c4-l1`、および RT contract の `test-rt` が exit 0 だったことである。
- Formal Verification: NotRun。formal verification 対象の journal wire codec、authorization boundary、concurrency/model proof target を変更していないため。`check`/`lint`/`test` と typed boundary oracle は canonical 検証だが formal proof とは主張しない。
- pstack session subagent review: NotRun。ユーザー指定どおり quota escalation avoidance のため pstack session subagents / swarm / poteto-agent を使わず、親セッションで直接調査・実装・検証した。

## Canonical verification

| command | exit | verdict |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | InfrastructureFailure |
| `mise run check synvelis-player` | 0 | Pass |
| `mise run lint synvelis-player` | 0 | Pass |
| `mise run test synvelis-player` | 0 | Pass |
| `mise run check synvelis-app` | 0 | Pass |
| `mise run lint synvelis-app` | 0 | Pass |
| `mise run test synvelis-app` | 0 | Pass |
| `mise run test-tim03-fault-isolation` | 0 | Pass |
| `mise run test-tim03-stateful-boundary` | 0 | Pass |
| `mise run test-tim03-capability-matrix` | 0 | Pass |
| `mise run test-tim03-l1` | 0 | Pass |
| `mise run test-tim03-transport` | 0 | Pass |
| `mise run test-pc-c4-l1` | 0 | Pass |
| `mise run test-rt` | 0 | Pass |
| `mise run check-headless-deps` | 0 | Pass |
| `mise run check-ruviform-rev` | 1 | InfrastructureFailure |
| `mise exec -- prek run --all-files` | 0 | Pass |

分類: `fmt-check` は Windows path length OS error 206 で rustfmt 起動前に失敗する環境制約のため InfrastructureFailure。補助証拠（canonical=mise）として scoped `cargo fmt -p synvelis-player -p synvelis-app` は exit 0。`check-ruviform-rev` は lease 外の ignored vendor `ui/vendor/ruviform` が stale（REV `20a24a66...` vs lock `29ee7958...`）で InfrastructureFailure。lease・task 制約上 vendor は変更していない。それ以外は Pass。

ログは `canonical-logs/`、machine summary は `observability-adoption-summary.json`。

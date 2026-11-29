# TIM-03 automation/frame-offset finite matrix — verification note

## 対象

- target SHA: `770ea304b4e860c405113dfb32ef13e802ace8d5`（test/docs 実装 commit。evidence 追加自体は実行対象コードを変更しない）
- base `origin/main`: `e17bc97e12add700bbee3d648b9ff576921c4b42`（PR #725 merge 済み main）
- ruviform resolved revision: `ef848f5c12a7b31a86c4c8a7196c22a1517a1f11`
- OS/Arch: Windows x86_64
- Rust toolchain: `rustc 1.99.1 (58cf8f9c3 2026-10-13)`
- canonical lane: `mise run test-tim03-automation-frame-matrix`

PR #725 merge 済み main を fast-forward で取り込んだため、gitignore された UI vendor 環境だけを `mise run sync-ui-deps` で lock rev に合わせた。これは tracked diff を持たない環境整合であり、本 slice で ruviform pin bump、`Cargo.lock` 更新、vendor の tracked 変更は行っていない。

## Matrix verdict

| format | positive Pass | invalid NotRun | Unsupported | zero test / all ignored |
| --- | ---: | ---: | ---: | --- |
| VST3 | 11 | 1 | 6 | いずれも否定 |
| CLAP | 11 | 1 | 6 | いずれも否定 |

positive row は `W=100/128/256` × valid in-window offset を網羅する。W=100 では `0/1/last(99)`、W=128 では `0/1/100/last(127)`、W=256 では `0/1/100/last(255)` である。W=100 の requested offset `100` は `offset == window` であり次 block head を指すため、valid cell に clamp せず typed invalid/out-of-window negative として NotRun に分類した。

各 positive row は最初の measurement window に 1 件の automation event を置き、次 window に異なる offset の第 2 event を置く。第 2 control application は第 1 event window の完了後にだけ行う。これにより、single-event frame offset、same-parameter ordered events、異なる frame offset の複数 event、plan generation/call_start ledger order、PCM transition order を production seam が表現できる範囲で固定する。

same-instant duplicate と同一 window 内の複数 same-parameter automation event は、現行 production automation model（1 tick に target ごと 1 scalar、1 plugin param に 1 owner、live plan wholesale replacement）では表現できない。そのため geometry ごとに Unsupported row として記録し、別時刻へずらした fake positive にはしていない。

## Independent oracle

- fixture law: locked ruviform `test_gain` は `plain_gain = normalized * 2`、default gain `1.0`、event offset inclusive の sample-accurate application。
- values: normalized `0.25 -> plain 0.5`、normalized `0.75 -> plain 1.5`。
- frame indexing: `reconstructed_physical_frame = call_start + frame_offset`。event は `frame_offset` frame 自身から新しい gain を使う。
- latency: L1 lookahead latency は `2 × activated max_frames`。この production seam では activated max_frames が Wなので `2W`。
- PCM: activation/lookahead/transport-chase prefix を除いた出力末尾 2 measurement block について、両 channel の全 sample を tolerance `1e-6` で比較した。両 transition offset は比較対象 tail 内にあり、除外規則で隠していない。全 positive rowで max abs diff は `0.0`。
- ledger/plan: 各 rowで `position_frame`、`call_start`、`frame_offset`、reconstructed physical frame、dispatch stage、single-event plan snapshot、increasing plan generation を記録した。

## Artifact evidence

runner/fixture/staged fixture の SHA-256 は全 row JSONL に記録した。代表値は次のとおり。

| format | fixture SHA-256 | staged fixture SHA-256 | runner SHA-256 |
| --- | --- | --- | --- |
| CLAP | `1a7c1ad5a40c6b8337e0cb8ff6c0eaa4c08a6306b46c01709db4132f28460d8c` | 同一 | `2d94d864b8c902119e62cc78084a0510331ab2318e3adfe74d05120b68def277` |
| VST3 | `cd800aced91b76bae4c54d0870f16355ab581da49c74ee9792a042fa1be0644f` | 同一 | `7022359ed4f69aef0928e21e7d6bf34207de429f0bbea565cb3b6653188013fd` |

artifact missing、runner/fixture/staging hash mismatch、zero test、all ignored/skip はいずれも観測されなかった。

## Transport coexistenceと限界

全 positive rowの初回 control application は public command `Seek(0)`/`Play` を automation tick と同じ batch に置く。これは head public transport command との共存における automation/frame-offset 非干渉の証拠である。natural loop wrap は本 matrix の証拠にしていない。`test_gain` は `TransportInfo` を消費しないため、interior transport ordering や plugin-side transport precision の証拠にも昇格しない。

## Production path declaration

automation 入力は `ProjectOp::AddParameterTarget`、`ProjectOp::AddAutomationLane`、`ProjectOp::WriteAutomationRegion`、production composition、`control_apply_transport` automation tick だけを通した。direct endpoint injection、runner bypass、caller-supplied `TransportInfo`、test-only child seeding、child argv/env による値注入は使っていない。production src、ruviform source/pin、`Cargo.toml`、`Cargo.lock`、TIM-04 state/evidence は変更していない。

## Canonical verification

| lane | command | exit | verdict |
| --- | --- | ---: | --- |
| fmt-check | `mise run fmt-check` | 1 | InfrastructureFailure |
| check synvelis-app | `mise run check synvelis-app` | 0 | Pass |
| lint synvelis-app | `mise run lint synvelis-app` | 0 | Pass |
| test synvelis-app | `mise run test synvelis-app` | 0 | Pass |
| automation matrix | `mise run test-tim03-automation-frame-matrix` | 0 | Pass |
| TIM-03 transport | `mise run test-tim03-transport` | 0 | Pass |
| frame boundary matrix | `mise run test-tim03-frame-boundary-matrix` | 0 | Pass |
| TIM-03 L1 | `mise run test-tim03-l1` | 0 | Pass |
| fault isolation | `mise run test-tim03-fault-isolation` | 0 | Pass |
| instrument transport | `mise run test-tim03-instrument-transport` | 0 | Pass |
| production transport | `mise run test-tim03-production-transport` | 0 | Pass |
| dynamic musical transport | `mise run test-tim03-dynamic-musical-transport` | 0 | Pass |
| PC-C4 L1 | `mise run test-pc-c4-l1` | 0 | Pass |
| RT | `mise run test-rt` | 0 | Pass |
| headless deps | `mise run check-headless-deps` | 0 | Pass |
| ruviform rev | `mise run check-ruviform-rev` | 0 | Pass |
| prek | `mise exec -- prek run --all-files` | 0 | Pass |

`mise run fmt-check` は workspace-wide `cargo fmt --all -- --check` が Windows path length `os error 206` で起動できない InfrastructureFailure であり、product defect ではない。canonical Pass の代替にはしないが、補助証拠として `cargo fmt -p synvelis-app -- --check`（canonical = mise）を実行し exit 0 を確認した。

詳細な開始/終了時刻、target SHA、ruviform revision、row evidence は `canonical-verification.jsonl` と `tim03-automation-frame-matrix.jsonl` に記録した。direct cargo は補助証拠に限定し、canonical verdict は mise lane の結果である。

## 残存限界

- same-instant duplicate / same-window multi-event automation は現行 production model では Unsupported。
- positive ordering は連続する 2 process window における control application、plan generation、ledger、PCM ordering であり、same-window multi-event ordering ではない。
- TIM-04 state、precision certification、arbitrary interior command scheduling、GUI-L2/EXT-L3、macOS/Linux runtime、3OS CI、AudioLens cross-consumer は Pass と主張しない。
- docs index（`docs/**/README.md`）は編集・再生成していない。Coordinator が統合時に整備する。

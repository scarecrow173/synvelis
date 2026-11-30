# TIM-03 loop/transport + automation coexistence matrix — verification note

## 対象

- target SHA: `5cf7f62492781ac2404f9b3321a57014311fc73f`（test/docs/mise task 実装 commit。evidence 追加自体は実行対象コードを変更しない）
- base `origin/main`: `a62ec9258e0389050f46dfd33d50c0f1c2b52188`
- ruviform resolved revision: `36867defc8db395768ddf397bfe746466dcb8542`
- OS/Arch: Windows x86_64
- Rust toolchain: `rustc 1.99.1 (58cf8f9c3 2026-10-13)`
- canonical lane: `mise run test-tim03-loop-automation-coexistence`

## Matrix verdict

| format | cross-chain positive Pass | invalid NotRun | Unsupported | zero test / all ignored |
| --- | ---: | ---: | ---: | --- |
| VST3 | 11 | 1 | 3 | いずれも否定 |
| CLAP | 11 | 1 | 3 | いずれも否定 |

positive row は `W=100/128/256` × valid in-window offset を網羅する。W=100 では `0/1/last(99)`、W=128 では `0/1/100/last(127)`、W=256 では `0/1/100/last(255)` である。W=100 の requested offset `100` は `offset == window` であり次 block head を指すため、valid cell に clamp せず typed invalid/out-of-window negative として NotRun に分類した。

## Independent oracle の結果

instrument chain では production `SetLoop`/`Seek`/`Play` と committed tempo-map revision 2（93.750 BPM）の下で、loop entry後の clickと wrap後の clickを independent click lawで照合した。全 22 positive rowで observed click positions は expected click positions と一致し、max click amplitude diff は `0.0`、max non-click instrument magnitude は `0.0`、observed transport span の loop occurrence は 1 以上だった。

gain chain では production `ProjectOp` automation lane/regionと `control_apply_transport` tickだけを使い、ledger の `position_frame`、`call_start`、`frame_offset`、`reconstructed physical frame`、increasing plan generation、PCM transitionを照合した。independent law は `plain_gain = normalized * 2` で、normalized `0.25/0.75` は plain `0.5/1.5` である。全 positive rowで measurement tailの max abs diff は `0.0`、tolerance `1e-6` 内だった。

master mix しか観測できないため、stereo input `(+0.25,-0.25)` に対し `instrument=(L+R)/2`、positive gain magnitude `(L-R)/2` で分離した。これは mathematical oracle であり、solo/muteや endpoint bypassではない。分離根拠が成立しない stronger claim には使っていない。

## Artifact evidence

| format | fixture SHA-256 | staged fixture SHA-256 | runner SHA-256 |
| --- | --- | --- | --- |
| CLAP | `c8e5afa319d715fc52386e949971214dcab65e5f98dbeb1940af39d8832fa5e4` | `c8e5afa319d715fc52386e949971214dcab65e5f98dbeb1940af39d8832fa5e4` | `a66e9386b0562bc192455053d2413458af2fbf619c5aad0de2c765c15feb1850` |
| VST3 | `0a64f8680ee531a29e98155cd0ce6af58a6790ade8fa13679e697cb737f4e9d9` | `0a64f8680ee531a29e98155cd0ce6af58a6790ade8fa13679e697cb737f4e9d9` | `4d51be818fde864f7de86c0e8c199b19abb39c6d2eaafc1d419f8c3d9dae6c76` |

runner/fixture/staged hash mismatch、artifact missing、stale staged artifact、zero test、all ignored/skip、filter mismatchは観測されなかった。matrixは `matrix.jsonl` に 32 lines（22 Pass、2 typed-invalid NotRun、6 Unsupported、2 summary）ある。

## Production path と claim boundary

入力は production composition seam、production `ProjectOp`、`SessionRoutingEngine::control_apply_transport`、bridge ledger/plan の read-only observationだけを通した。direct endpoint injection、runner bypass、caller-supplied `TransportInfo`、test-only child seeding、child argv/env value injectionは使っていない。

証明したのは同一 run・同一 production transport/control clockにおける cross-chain coexistence/non-interferenceである。`test_instrument` 1 instance内で independently separable な click/voice出力と automatable gain orderingを観測できないため、same-plugin simultaneous ordering は全 geometryで Unsupported とし、Passへ昇格していない。same-window multi-event automationや same-instant duplicate automationも positive evidenceにしていない。

gain processorへも同じ transport batchを stageしているが、これは absolute media positionを持つ automation planを shared scheduling clockへ揃える alignmentであり、`test_gain` が transportを消費した証拠ではない。instrument transport oracleと gain automation oracleは分離して解釈した。

## Canonical verification

| lane | command | exit | verdict |
| --- | --- | ---: | --- |
| fmt-check | `mise run fmt-check` | 1 | InfrastructureFailure |
| check-synvelis-app | `mise run check synvelis-app` | 0 | Pass |
| lint-synvelis-app | `mise run lint synvelis-app` | 0 | Pass |
| test-synvelis-app | `mise run test synvelis-app` | 0 | Pass |
| check-synvelis-player | `mise run check synvelis-player` | 0 | Pass |
| lint-synvelis-player | `mise run lint synvelis-player` | 0 | Pass |
| test-synvelis-player | `mise run test synvelis-player` | 0 | Pass |
| test-tim03-loop-automation-coexistence | `mise run test-tim03-loop-automation-coexistence` | 0 | Pass |
| test-tim03-automation-frame-matrix | `mise run test-tim03-automation-frame-matrix` | 0 | Pass |
| test-tim03-frame-boundary-matrix | `mise run test-tim03-frame-boundary-matrix` | 0 | Pass |
| test-tim03-instrument-transport | `mise run test-tim03-instrument-transport` | 0 | Pass |
| test-tim03-production-transport | `mise run test-tim03-production-transport` | 0 | Pass |
| test-tim03-dynamic-musical-transport | `mise run test-tim03-dynamic-musical-transport` | 0 | Pass |
| test-tim03-fault-isolation | `mise run test-tim03-fault-isolation` | 0 | Pass |
| test-rt | `mise run test-rt` | 0 | Pass |
| check-headless-deps | `mise run check-headless-deps` | 0 | Pass |
| check-ruviform-rev | `mise run check-ruviform-rev` | 0 | Pass |
| prek-all-files | `mise exec -- prek run --all-files` | 0 | Pass |

`mise run fmt-check` は workspace-wide `cargo fmt --all -- --check` が Orca worktree path上で Windows path length `os error 206` を返す InfrastructureFailure であり、product defectとして判定できる実行ではなかった。canonical Passの代替にはしないが、補助証拠（canonical = mise）として `cargo fmt -p synvelis-app -- --check` を実行し exit 0 を確認した。短い `/g/repositry/audio-products/synvelis` では同じ workspace-wide cargo fmt が exit 0 だったため、差は worktree path length に起因する環境条件と判断した。

ローカル検証は変更範囲の検証であり、統合検証は merge後の対象 SHAに対するCI証拠である。詳細な開始/終了時刻、command、exit code、log pathは `canonical-verification.jsonl`、row evidenceは `matrix.jsonl`、canonical laneの raw outputは `logs/` に記録した。

## 残存限界

- arbitrary interior command scheduling、same-window multi-event automation、same-instant duplicate automation、precision certification/CapabilityMatrix provenance、production scan/registry、endpoint detach receipt、TIM-04 state quality、GUI/EXT-L3/3OS/AudioLens cross-consumerは Passと主張しない。
- production src、ruviform source/pin、Cargo.toml/Cargo.lock、vendorは変更していない。
- docs index（`docs/**/README.md`）は編集・再生成していない。Coordinatorが統合時に整備する。

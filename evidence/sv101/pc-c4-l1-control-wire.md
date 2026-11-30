# PC-C4 L1 `syn.control.*` wire — verification record

- 実行日: 2026-12-01 (Windows)
- ブランチ: `test/101-control-wire-l1`
- ruviform pin: `f4d1334ef22af7b9781b27166c763512e8b1f44c`（本 PR は pin bump なし）
- machine-readable evidence: `pc-c4-l1-control-wire.jsonl`（VST3/CLAP 各 1 行）

## 実測サマリ

| 項目 | CLAP | VST3 |
| --- | --- | --- |
| wire fast write | `delivered` | `delivered` |
| fast ledger | `call_start=1280`, `frame_offset=132`, position 900 | 同左 |
| automation oracle | `call_start=5376`, `frame_offset=36`, position 4900 | 同左 |
| PCM oracle | unity block が half block より先、wrong quarter 0 | 同左 |
| status | generation/active generation 1、frame base 48000/1、surface bound 1、tick/drain attached | 同左 |
| observe success | target row `dispatched`、実 value/position、`fed=0`、`receipts=[]` | 同左 |
| output report drain | attached/drained、`param_reports=0`、`reported=0` | 同左 |
| wrong-target observations | 0 | 0 |
| stale generation after replacement | `service_error` | `service_error` |

fixture provenance: CLAP fixture size 1114112 / SHA-256 `baf63b221870cf45584a28e7f52231ffef6da1e56f7ccd45414d8579b6fa2d1d`、runner size 1467392 / SHA-256 `daead70c32bff5997626a6e1baaab652d7335952127de2d8d87924feb4459c17`。VST3 fixture size 693760 / SHA-256 `2fbecec49d682d356f4b6a00858f84930b48104fbebc1016c5407b59e9b6e942`、runner size 1450496 / SHA-256 `e14fd456e30803866d9e75d994841f70833d33e5fc71f5713c38f5b2ee873cfc`。

## 判定と制限

- Pass（headless / production out-of-process L1 real ABI）: wire `fast_control`、status、observe の `dispatched` success、typed invalid/blocked/fail-closed、ledger projection、PCM oracle、wrong-target 0。
- Unsupported: `test_gain` は output parameter report を emit しないため、`Reported`/`fed>0` success は未検証。`param_reports=0` と `fed=0` を正直に記録し、成功を捏造しない。
- `receipts=[]` は failure ではない。engine-driven `observe_block` が scheduler receipt channel を先に drain する drain-once contract であり、applied-generation evidence は `control_drain_observations` 側で照合した。
- readonly、dynamic removal、offline parity、GUI、cross-consumer/AudioLens/3OS は本 slice 外。

## Canonical verification lane

| command | exit | result |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | InfrastructureFailure: Windows `os error 206` known constraint。全 package 個別 `cargo fmt -p <package> -- --check` は Pass（補助証拠） |
| `mise run check synvelis-app` | 0 | Pass |
| `mise run lint synvelis-app` | 0 | Pass |
| `mise run test synvelis-app` | 0 | Pass |
| `mise run check synvelis-player` | 0 | Pass |
| `mise run lint synvelis-player` | 0 | Pass |
| `mise run test synvelis-player` | 0 | Pass |
| `mise run test-pc-c4-l1` | 0 | Pass |
| `mise run test-rt` | 0 | Pass |
| `mise run check-headless-deps` | 0 | Pass |
| `mise run check-ruviform-rev` | 0 | Pass（初回 stale vendor を `mise run sync-ui-deps` で復旧後） |

# sv176 evidence — same-instance editor host

- base SHA（探索時点）: `ff871dbe3a7129b922c98ef0d257709881b69cfc`
- 最終取込 main: `e17bc97e12add700bbee3d648b9ff576921c4b42`（PR #725 込み、ruviform pin `ef848f5c12a7b31a86c4c8a7196c22a1517a1f11`）
- OS: Windows 11 x86_64（ローカル worker）
- 範囲: headless deterministic / GPUI-simulated・semantic wiring / uitest / static native build-link。real GUI evidence ではない。

## canonical 検証（最終 HEAD、ローカル）

| コマンド | exit | 分類 | verdict |
| --- | ---: | --- | --- |
| `mise run check synvelis-app` | 0 | Required | Pass |
| `mise run lint synvelis-app` | 0 | Required | Pass |
| `mise run test synvelis-app` | 0 | Required | Pass |
| `mise run check-app-native` | 0 | Required | Pass |
| `mise run lint-app-native` | 0 | Required | Pass |
| `mise run build-app-native` | 0 | Required | Pass（static build/link のみ。実窓実行証拠ではない） |
| `mise run check-app-gpui` | 0 | Required | Pass |
| `mise run lint-app-gpui` | 0 | Required | Pass |
| `mise run test-app-gpui` | 0 | Required | Pass（GPUI-simulated/semantic wiring。real child HWND/pixel/input ではない） |
| `mise run check-app-uitest` | 0 | Required | Pass |
| `mise run lint-app-uitest` | 0 | Required | Pass |
| `mise run test-app-uitest` | 0 | Required | Pass（external-control/headless seam。real OS GUI ではない） |
| `mise run check-headless-deps` | 0 | Required | Pass |
| `mise run fmt-check` | 0 | Required | Pass（short-path detached worktree `G:\s176fmt` で同一 HEAD を検査）。長い Orca worktree path 上では `cargo fmt --all` が全 workspace ファイルを 1 つの rustfmt コマンドへ連結し、verbose 実測 34,130 chars が Windows `CreateProcess` 上限 32,767 chars を超えて `os error 206` で起動失敗する環境制約を確認。short path では canonical コマンドが exit 0 |

`crates/synvelis-player/src/host.rs` / `routing_engine.rs` は変更していないため synvelis-player lane はこの slice の必須対象外。

## slice 固有の deterministic evidence

| 対象 | verdict |
| --- | --- |
| `production_injected_host_opens_same_live_instance` | Pass: project stable id が composition-owned host の live endpoint に解決され、`syn.plugin_dock.open` が同一 shared host 上で session open する |
| `production_injected_host_empty_registry_is_unavailable` | Pass: production injection 済みでも host/endpoint 不在を fabricated handle にせず wire `unavailable` で返す |
| composition unit `same_instance_resolution_*` 5件 | Pass: unknown id、identity drift、missing/foreign endpoint、generation retire、matching live endpoint の fail-closed matrix |
| 既存 `PluginDock` lease/session/window-loss/projection suite | Pass: 既存 lease redemption、session state machine、NativeSlotProjection を維持 |

## PD-01/PD-02 blocker gate

- `pd-01-02-native-dock-blocker-gate.md` と `pd-01-02-native-dock-gate.{jsonl,summary.json}` は `sv176-pd-native-dock-gate/v2` の blocker oracle 証跡である。`execution: pass` は current unsupported blocker shape の検証成功を意味し、Native Dock pass ではない。
- negative control の入口は `mise run test-pd-native-dock-gate-negative`。wrong-source ingestion と missing artifact identity を含む deterministic controls に加え、runner missing の実 lane control は `pd-01-02-native-dock-gate.negative-runner-missing.summary.json` に記録する。

## 未実施・除外

- real OS window、real child HWND/native container、pixel/input/IME/popup、PD-01〜07 verdict、computer-use 実GUI受入、市販 plugin、AU 実GUI: NotRun/Deferred。本 evidence を製品 Native Dock Pass に昇格しない。
- rf#630 real ABI test plugin/test editor の real GUI attach: NotRun/Deferred。headless seam では L1 docked/reattach は現行 pin の構造制約により Unsupported の defined refusal evidence に留める。
- Windows DComp 既知問題は未解消として扱い、本 slice で受入しない。
- macOS/Linux 実GUI/実 device/実 plugin: NotApplicable/Deferred。ローカル evidence は Windows のみで、OS 横断 CI は merge 後の対象 SHA 証拠に委譲する。

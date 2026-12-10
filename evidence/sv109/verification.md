# SF-06 Cross Gate — Verification Record（2026-12-11 再実行）

Issue [#109](https://github.com/scarecrow173/synvelis/issues/109) の coverage 監査に伴い、現行 HEAD `0ff4906d661aba6da670fb163f9ae63886fa183b`（ruviform `b252684211675b7bcc1f5cfd0a0611f7858d9165`）で headless lane を再実行した記録。2026-11-15 版（SHA `86715f9a`）からの差分は RCP-04/RCP-07/TIM-03/04/monitor/rcd fixture の merge による coverage 拡大であり、本 run はそれらを含む全 headless suite の pass を確認するものである。

## 実行環境

| 項目 | 値 |
| --- | --- |
| synvelis HEAD | `0ff4906d661aba6da670fb163f9ae63886fa183b` |
| ruviform rev | `b252684211675b7bcc1f5cfd0a0611f7858d9165`（`Cargo.lock` 解決値） |
| OS | Windows（worktree `G:\orca\workspaces\synvelis\sv109-sf06-audit`） |
| 実行日 | 2026-12-11 |

## Lane 結果

| Lane | コマンド | 結果 |
| --- | --- | --- |
| fmt | `mise run fmt-check` | ✅ Pass（413 target roots、2 rustfmt batches、差分なし） |
| test project | `mise run test synvelis-project` | ✅ Pass（全 test binary `test result: ok`、fail 0） |
| test player | `mise run test synvelis-player` | ✅ Pass（`sf03_*`/`sf04_*`/`tim03_*`/`tim04_*`/`rcp_04`/`sf_xr_01`/`sf06_send_path_pcm`/`monitor*`/`ctl_02`/`nonfinite_output` 等を含む全 binary ok） |
| test render | `mise run test synvelis-render` | ✅ Pass（`rcp07_gate` 7 test・`tim04_offline_export*`・`tim04_plugin_state`・`tim04_rcp01_state_projection`・`rcd_04_rt_comp_pcm`・`cb06_strip_render`・`rcp01..05` 等を含む全 binary ok。`tim04_offline_export_l1` 2 test は artifact-dependent のため ignored＝仕様通り） |
| test workspace | `mise run test synvelis-workspace` | ✅ Pass（`rcp_selection_integration` の `rcp_ex01..ex05`・`sf_05`/`sf_05_s2`・`sf03_revision`・`sf04_s2_probe_trace` 等を含む） |

## 備考

- `cargo test --locked` を使用。lockfile 整合のため `Cargo.lock` は変更していない。
- `tim04_offline_export_l1` の 2 test は `ignored, artifact-dependent L1 lane: run mise run test-tim04-offline-export-l1` であり、default lane では skip が正しい挙動。L1 artifact lane は別途 `mise run test-tim04-offline-export-l1` で実行する設計。
- 本 run は headless lane のみ。実 OS GUI（#114）・native plugin 実機（#176）・real device（#115/#126/#127/#128）・consumer（AudioLens）・Gate A/B/C は対象外であり、`coverage.md` の NotRun/Deferred 記載と一致する。

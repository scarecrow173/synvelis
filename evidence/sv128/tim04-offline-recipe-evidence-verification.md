# synvelis#128 — TIM-04 offline recipe evidence slice 再検証台帳

synvelis PR #961（TIM-04 slice: `PluginStateEvidence` 投影 +
offline recipe per-processor Strict gate）の Judge REJECT
（3 回打ち切り後、指示書 §4 により公開 API 互換性是正として再開）
対応後の再検証。blocking defect — `ExportRequest.plugin_state` /
`ExportReceipt.plugin_state` を `Option<PluginStateEvidenceRecipe>`
へ変える非 additive な公開契約変更 — を、Evidence-aware API の
companion-input 化で解消した。`PluginStateRecipe`・
`ExportRequest`・`ExportReceipt` の既存公開契約（field・型・構築・
読み取り）は main と byte 同一に復元し、per-processor evidence は
新規型 `PluginStateEvidenceRecipe`・新規 receipt
`EvidenceExportReceipt`・新規 entry point
`export_with_plugin_state_evidence` /
`export_with_host_and_plugin_state_evidence` が request の隣に運ぶ。
Legacy API と新規 API は同一 Render Engine（`run`）を共有する。
本台帳は Issue の受入または Close を主張しない。

## 実行条件

- 検証実行 head: `2ee6fc39879342c6e6b53064402ec90af33219dc`
  （全コマンドをこの head の working tree で実行。`exits-recipe-evidence.txt`
  の `run_head` が正本。この head 以降の差分は `evidence/` のみで、
  `crates/` 以下に変更はない）
- merge 内容: `origin/main` `5ca9b012387a7f50f69cff555a137f90318c1a5e`
  を merge 済み（#972 `sv659-slice46` までの最新 main を取り込み済み。
  merge commit `c6c583a7`、branch は main より 14 commit ahead）
- Ruviform 解決 SHA: `b252684211675b7bcc1f5cfd0a0611f7858d9165`
  （`Cargo.lock` 解決 rev）
- OS/arch: `Microsoft Windows 11 Pro 10.0.26300` / `x64`
- 工具: Rust `1.99.1`（`58cf8f9c3`、rustup 管理）、mise 管理
  toolchain、default features
- Assurance level: Example Tested。headless/mock lane のみ。
  実 plugin ABI・GUI-L2・EXT-L3 は本 slice の対象外
  （`docs/test-specs/tim04-offline-recipe-evidence.md` の
  Verification lanes に従い NotRun）

## Case verdict

| Case | 期待 | 観測 | verdict | log |
| --- | --- | --- | --- | --- |
| `SV128-API-01` 公開 API additive・構築互換 | `PluginStateRecipe`・`ExportRequest.plugin_state`・`ExportReceipt.plugin_state` が main と同一の型・field・構築・読み取りを維持し、per-processor records は別経路が担う | `git diff origin/main` で `spec.rs`/`job.rs`/`preflight.rs` の削除行は doc comment と private helper のみ — 公開契約の型・field・signature 変更ゼロ。`ExportRequest.plugin_state`/`ExportReceipt.plugin_state` は `Option<PluginStateRecipe>` のまま。`tests/tim04_plugin_state.rs` は main と byte 同一（diff 0 行）で compile・6/6 pass — main 時代 consumer 相当コードが無変更で動くことの live 証拠。evidence は `PluginStateEvidenceRecipe` + `EvidenceExportReceipt` + 2 entry point が担う | Pass | [test-synvelis-render.log](test-synvelis-render.log) |
| `SV128-EVID-01` current-head evidence | 検証実行 head に束縛された raw log + SHA-256 の evidence が `evidence/sv128/` に存在する | 本台帳・`exits-recipe-evidence.txt`・16 本の raw log を `run_head=2ee6fc39` に束縛して追加。前 slice・別 head の記録は転用していない | Pass | 本ファイル |
| `SV128-GATE-01` Strict gate 非回帰 + §4.6 拡張 | per-processor coverage・exact eligibility・binding 一致の fail-closed gate が維持され、manifest digest 必須・project_revision provenance・ambiguity 拒否が加わる | `tests/tim04_plugin_state_evidence.rs` 17 passed / 0 failed（non-exact class 行列・manifest digest・revision 不一致・coverage 欠落/重複/同数異 ID/absent processor・binding descriptor/version/capability 不一致・Unresolved project binding・external dependency 非 exact・evidence+legacy 同時指定 ambiguity・Standard/None 非 gate・e2e preflight 前拒否・receipt verbatim）。legacy gate `preflight_plugin_state` は main と byte 同一 | Pass | [test-synvelis-render.log](test-synvelis-render.log) |
| `SV128-PROJ-01` project 側非回帰 | `PluginStateEvidence` 投影・`evidences()`・`of_evidence` の project 契約が維持される | `mise run test synvelis-project` 802 passed / 0 failed / 3 ignored | Pass | [test-synvelis-project.log](test-synvelis-project.log) |
| `SV128-PLAYER-01` player 非回帰 | synvelis-player の plugin-state session 契約が維持される | `mise run test synvelis-player` 415 passed / 0 failed / 13 ignored | Pass | [test-synvelis-player.log](test-synvelis-player.log) |
| `SV128-APP-01` app 非回帰 | synvelis-app の TIM-04 wiring が維持される | `mise run test synvelis-app` 612 passed / 0 failed / 55 ignored | Pass | [test-synvelis-app.log](test-synvelis-app.log) |
| `SV128-WS-01` 下流 crate 型検査 | synvelis-workspace（synvelis-render の直接依存先）の全 target が compile する | `mise run check`/`lint synvelis-workspace` exit=0（`--all-targets` で test/bench 含む全 target の型検査。export API 面は workspace 未使用 — `policy`/`render_job`/`artifact`/`recipe` module のみ消費） | Pass | [check-synvelis-workspace.log](check-synvelis-workspace.log), [lint-synvelis-workspace.log](lint-synvelis-workspace.log) |
| `SV128-RT-01` RT 契約非回帰 | `rt_` filter の RT no-alloc/no-block 契約が維持される | `mise run test-rt` workspace 全 test binary で 204 passed / 0 failed / 16 ignored | Pass | [test-rt.log](test-rt.log) |
| GUI-L2 / EXT-L3 / 実 plugin ABI lane | 実 GUI・実 ABI での確認 | 本 slice は recipe evidence 構造と preflight gate のみ。test-spec で NotRun 指定 | Required / NotRun | なし |

## 実行コマンドと結果

全コマンドを検証実行 head `2ee6fc39879342c6e6b53064402ec90af33219dc`
の working tree で実行した。exit code の正本は
[exits-recipe-evidence.txt](exits-recipe-evidence.txt)（全 16 件 exit=0）。
各 raw log の SHA-256 は次表のとおり（64 hex 完全表記）。

| command | exit | raw log | SHA-256 |
| --- | --- | --- | --- |
| `mise run fmt-check` | 0 | [fmt-check.log](fmt-check.log) | `f489a428ee8704c62f24084d82b2bf41ff426dd498a69ed9e74f761ba75f9f07` |
| `mise run check synvelis-project` | 0 | [check-synvelis-project.log](check-synvelis-project.log) | `a867cef8b559be2d33b9fd739c97d1a0f941447574d403c99922cf63d336921f` |
| `mise run lint synvelis-project` | 0 | [lint-synvelis-project.log](lint-synvelis-project.log) | `0c36aa6dd1466775a40fe1d6c1a6b9e82c2904c524930cd044fdb567a8436239` |
| `mise run test synvelis-project` | 0 | [test-synvelis-project.log](test-synvelis-project.log) | `9f7686a447cebf211eda04a6a50db30fc934d1a3ca56a04013dcebc39a9a7425` |
| `mise run check synvelis-render` | 0 | [check-synvelis-render.log](check-synvelis-render.log) | `cf5754456ae10dedee232ed7338ea86cd69a8b6272d719b48f91c5384fa19fd3` |
| `mise run lint synvelis-render` | 0 | [lint-synvelis-render.log](lint-synvelis-render.log) | `f1cb0e91144055ee0f3f499be4396116d8a45da9a139dcd274d48d4101227320` |
| `mise run test synvelis-render` | 0 | [test-synvelis-render.log](test-synvelis-render.log) | `f1986bc760a3ab316904d353e09214cb34cefb6af1747960d82d807da703ec38` |
| `mise run check synvelis-player` | 0 | [check-synvelis-player.log](check-synvelis-player.log) | `10a01cc9a94bc28d761daa203402e3b2cfc8fbb3564853336780d497a4d0d7ee` |
| `mise run lint synvelis-player` | 0 | [lint-synvelis-player.log](lint-synvelis-player.log) | `a6876e23578200cb2a189963a579562fdac7776a49642dee1daa3278c0c1dc74` |
| `mise run test synvelis-player` | 0 | [test-synvelis-player.log](test-synvelis-player.log) | `603d9e1f6467bfeac30991457cb3fe8f320ccbdc83461d30dd2370742aaf609a` |
| `mise run check synvelis-app` | 0 | [check-synvelis-app.log](check-synvelis-app.log) | `bc9e1daf0030db67128744826b218148c7e57c5cdc82de63fc4dfa572b4881dc` |
| `mise run lint synvelis-app` | 0 | [lint-synvelis-app.log](lint-synvelis-app.log) | `800a1ba8a4d19043f9dedfc5e696504043fcd1864651a87f11154ef2777c984b` |
| `mise run test synvelis-app` | 0 | [test-synvelis-app.log](test-synvelis-app.log) | `650cf345192479a26066c700fbfda644fc834a5b8409cac13c7f5ff07ad38554` |
| `mise run check synvelis-workspace` | 0 | [check-synvelis-workspace.log](check-synvelis-workspace.log) | `17caf5cd548f0d1a5f4bf65ceb584f710fc7d76298311b785ecf3a719227b8b3` |
| `mise run lint synvelis-workspace` | 0 | [lint-synvelis-workspace.log](lint-synvelis-workspace.log) | `9e1e61f07e9fe856402a58d66d0bf4a43f1508079bc4345898616cdcf5a9be0f` |
| `mise run test-rt` | 0 | [test-rt.log](test-rt.log) | `4e02ec7c3c1b8825fd1233bb35fa341f11d6da9a62787e87a4df9ac4726b5fd8` |

`test-synvelis-render.log` の `tests/tim04_plugin_state.rs` は
main と byte 同一の file で 6 passed / 0 failed、
`tests/tim04_plugin_state_evidence.rs` は 17 passed / 0 failed
（crate 全体で 157 passed / 0 failed / 2 ignored、16 test binaries
+ doc-tests）。`test-synvelis-project.log` は 802 passed / 0 failed /
3 ignored。`test-synvelis-player.log` は 415 passed / 0 failed /
13 ignored。`test-synvelis-app.log` は 612 passed / 0 failed /
55 ignored。`test-rt.log` は `rt_` filter で workspace 全 test
binary を対象に 204 passed / 0 failed / 16 ignored。

## 補足

- 採用した Evidence-aware API 方式: request の隣に recipe を運ぶ
  companion-input + 専用 entry point（`export_with_host_and_event_programs`
  が transport programs を運ぶのと同じ形）。`ExportRequest` へ field
  追加・型変更・Builder 新設のいずれも既存公開契約を壊すか面を増やす
  ため不採用。`EvidenceExportReceipt { export: ExportReceipt,
  plugin_state }` は legacy receipt を内包し、同一 `run` が両 API の
  Render Engine を共有する — receipt の `export` view は legacy
  entry point の産物と同一。
- `PluginStateEvidenceRecipe` は `records` のみを payload として
  保持し、aggregate summary は `of_evidence` で都度導出するため、
  公開 field 同士の乖離（mirror desync）は型構造上発生しない。
  Strict gate は `records` と project routing の独立した正本のみを
  読む。evidence recipe と legacy `plugin_state` field の同時指定は
  `preflight_static_with_plugin_state_evidence` が
  `PreflightError::PluginStateQuality` で拒否する。
- legacy `PluginStateRecipe`・`ExportRequest.plugin_state`・
  `ExportReceipt.plugin_state`・`preflight_plugin_state`・
  `export`/`export_with_host`/`export_with_host_and_event_programs`
  の signature と挙動は main と同一。`run` 内部は
  `Result<RunCompleted, RunStop>` へ整理したが、公開 outcome への
  写像は等価。詳細は
  `docs/designs/tim04-offline-recipe-evidence.md` を参照。
- 既存 `evidence/sv128/` 配下の `*.jsonl` / `tim04-*.md` は前
  slice・別 head の記録であり、本 slice の Pass 証拠としては
  転用していない。

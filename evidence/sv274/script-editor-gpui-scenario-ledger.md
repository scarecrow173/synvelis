# SV274-NR-06 Script Editor GPUI semantic scenario 検証台帳

作成: 2026-12-05 / branch: `feature/274-script-editor-gpui-scenario`
対象 Issue: synvelis#274（本 slice 完了後も OPEN。close 対象ではない）

## 1. diagnostic-first baseline

- 着手 base / 最終検証時 `origin/main`: `031cbc46cecb26fe9927901fd656f7ddf4eccbcb`。
- PR 748（native Luau analyzer + CLI consumer）と PR 773（Script Editor
  composition/dock 配線）が main 入り済みであることを確認。
- 既存 `evidence/sv274/README.md` §3 は NR-04 Pass（Windows headless fixture）、
  NR-06 NotRun/Deferred だった。
- 既存 `scenario_gpui.rs` / `tests/common/scenario.rs` に Script Editor surface は
  なかった。`sv274_script_editor_wiring.rs` は FakeDriver + NativeShell の
  headless coverage を既に持っていたため、本 slice は不足していた GPUI semantic
  lane を追加した。

## 2. Case verdict

| Case | 内容 | 証跡 | Observed | Result |
| --- | --- | --- | --- | --- |
| SV274-GPUI-01 | production op path: `syn.script-editor.visual/open` を `GpuiDriver::intent_sink` 経由で発行し、adopted `ViewType::ScriptEditor` mount・attach・spec refresh・select/toggle/analyze を観測 | `scenario_gpui::gpui_script_editor_production_path_semantic_scenario` | `svscript.api/select` は `params={"row":0}`、`svscript.editor/toggle-api` と `svscript.editor/analyze` は params なし。status/source/API table/selection detail が refresh し、成功 receipt は `Applied`。driver=`GpuiSimulated`、capabilities=`SemanticAction`/`MultiWindow` | **Pass（GPUI semantic）** |
| SV274-GPUI-02 | typed failure projection | `scenario_gpui::gpui_script_editor_typed_failure_projection` | authority 不在は `unavailable`、result revision drift は `stale`、completion capability 不足は `unsupported`/`completion`。runtime/window Ready と analyzer unavailable は区別 | **Pass（GPUI semantic）** |
| SV274-WIRE-RCPT-01 | receipt 語彙衝突の回帰 | `sv274_script_editor_wiring::successful_action_result_is_an_applied_receipt_and_keeps_selection` | 成功 Result は `status="applied"`、`analyzer_status` を保持。実 wire Result を `ViewHost::deliver_event` へ渡すと row selection が `Some(0)`・`CommandPhase::Applied` | **Pass（FakeDriver/headless）** |
| SV274-NR-04 回帰 | 既存 wiring coverage | `sv274_script_editor_wiring` 既存 3 test | open/mount/spec refresh、unavailable、stale/unsupported が回帰しない | **Pass（FakeDriver/headless）** |
| SV274-NR-01 残件 | 実 Editor widget・IME・Focus・Undo・DPI・pixel・real OS gate | なし | 本 slice では実行しない。`GpuiGuiTest` はこれらの capability を申告しない | **NotRun** |
| production analyzer injection | native Luau analyzer / `synvelis-script-luau` の app 接続 | なし | test-only analyzer fixture の境界を維持。native analyzer の正しさは PR 748 evidence に分離 | **NotRun** |

## 3. receipt 語彙衝突の consumer 調査と修正

初期 scenario では、正しい `svscript.api/select` intent に対して ViewHost が
`phase=Rejected`・`selected=None` となった。原因は `syn.script-editor.action`
成功 Result の `data.status` が analyzer 状態語（`idle`/`ready`）で、
`CommandReceipt::from_result` の receipt 語彙（`accepted`/`queued`/`applied`/
`rejected`/`unsupported`）と衝突し、unrecognized status として `Rejected` に
写像されていたことである。

consumer 調査結果: repo 内で `syn.script-editor.action` を参照するのは
`service.rs`/`shell.rs` の routing、`sv274_script_editor_wiring.rs`、関連 docs
のみ。成功 Result の `status` を analyzer 状態として読んでいた repo 内 consumer
は wiring test assertion のみで、error details の `status` を読む test は別に
存在した。外部 consumer は repo 内からは確認できないが、script editor action は
view command の内部 surface op であり、無関係な op の status 語彙は変更していない。

修正: `crates/synvelis-app/src/ui_ops.rs` の script editor action 結果経路だけを
変更し、成功 Result の `status` は domain mutation 完了を示す receipt 語彙
`"applied"`、analyzer 状態は `analyzer_status` とした。error details では既存
`status` を残しつつ `analyzer_status` を additive に追加した。これにより analyzer
状態は非衝突キーで利用可能なまま、receipt commit を成立させた。

## 4. pstack Verification 分類

| 分類 | 状態 | 根拠 |
| --- | --- | --- |
| Runtime Verification | 実施 | 下表の canonical `mise run` lane を Windows 11 x86_64 で実行。canonical test は形式証明ではなく実行検証として記録する |
| Formal Verification | NotRun / NotApplicable | 本 slice は formal model/proof target を変更していない。canonical executable lane を formal proof と呼ばない |
| pstack GUI runtime drive | GPUI-simulated lane として実施 | `gpui-test` の `GpuiGuiTest`/`GpuiObserver` による semantic runtime drive。real OS window・pixel・IME ではない |
| 独立 review / real OS GUI verification | NotRun | worker slice の範囲外。実 OS/pixel/IME/Focus/Undo/DPI は synvelis#114/#267 系 gate に残す |

## 5. canonical 検証記録

OS: Windows 11 x86_64。対象 SHA: `464173265c3df91dee28215a466c2e80fa0afd3f`
（`031cbc46cecb26fe9927901fd656f7ddf4eccbcb` 上で検証した working tree を
commit 化した SHA）。この ledger の SHA 記入行だけを追加する docs-only
follow-up が最終 PR head に乗る場合でも、Rust code と test 内容は同じである。
cargo 直接実行は補助証拠、canonical は `mise run` lane。

| コマンド | Exit | Result | 備考 |
| --- | ---: | --- | --- |
| `mise run fmt-check` | 1 | **InfrastructureFailure** | Windows 引数長 `os error 206`。workspace fmt を Pass と書かない |
| `mise exec -- cargo fmt -p synvelis-app -p synvelis-workspace -p synvelis-automation -- --check` | 0 | **Pass（補助証拠）** | 変更関連 package 限定 |
| `mise run check synvelis-app` | 0 | **Pass** | canonical |
| `mise run lint synvelis-app` | 0 | **Pass** | canonical、warnings denied |
| `mise run test synvelis-app` | 0 | **Pass** | 557 passed / 0 failed / 47 ignored。ignored は Pass に数えない |
| `mise run check-app-native` | 0 | **Pass** | canonical |
| `mise run lint-app-native` | 0 | **Pass** | canonical、warnings denied |
| `mise run build-app-native` | 0 | **Pass** | canonical |
| `mise run check-app-gpui` | 0 | **Pass** | canonical |
| `mise run lint-app-gpui` | 0 | **Pass** | canonical、warnings denied |
| `mise run test-app-gpui` | 0 | **Pass** | 580 passed / 0 failed / 47 ignored。`scenario_gpui` の本 slice 2 test を含む。ignored は Pass に数えない |
| `mise run check-headless-deps` | 0 | **Pass** | canonical: no GUI framework deps in 12 headless crates |
| `mise exec -- prek run --all-files` | 0 | **Pass** | trailing whitespace/end-of-file/YAML/TOML/line ending/private key/actionlint |

補助証拠（canonical = mise）: `cargo test -p synvelis-app --test
sv274_script_editor_wiring` は 4 passed、`cargo test -p synvelis-app --features
gpui-test --test scenario_gpui gpui_script_editor` は 2 passed。

## 6. evidence 分離

- FakeDriver/headless Pass は NR-04/receipt regression の証拠であり、GPUI Pass ではない。
- `GpuiSimulated` semantic Pass は NR-06 の証拠であり、real OS/pixel/IME/Focus/Undo/DPI
  Pass ではない。
- 実 Editor widget、production analyzer injection、3OS/配布、docs index 整備は
  本 slice の残件である。

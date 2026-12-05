# SV274-NR-08 — production native analyzer composition の検証台帳

対象 slice: `feat/274-native-analyzer-composition`。
対象 OS: Windows 11 x86_64。canonical 検証は `mise run` lane。cargo 直接実行は
補助証拠として区別する。本 ledger の Pass は production composition の
headless regression evidence であり、実 Editor widget・実 OS GUI・pixel・IME
の受入ではない。

## diagnostic-first baseline

- diagnostic-first 着手時の base / `origin/main`:
  `4b9e28ec5b98591f3e8f72ec367afb81b4e7d4d1`。
- 検証中に `origin/main` は `a6b73aa427d01c880cc5bdeecf3d580bbe8bdc4b` へ進み、
  final validation 前に fast-forward で取り込んだ。incoming diff は sv115 の
  docs/evidence のみで、本 slice の code/docs/evidence と重ならなかった。
- PR #861 merge 済み。NR-06 は GpuiSimulated semantic Pass だが、real OS/pixel
  evidence ではない。
- `crates/synvelis-app/tests/scenario_gpui.rs` と
  `crates/synvelis-app/tests/sv274_script_editor_wiring.rs` は test-local fake
  authority を注入していた。
- `crates/synvelis-app/src/bin/synvelis-native.rs` の `compose_app` は
  production analyzer authority を注入していなかった。
- `ui_ops.rs` は optional authority を open/analyze path へ通す済みで、不足は
  production injection と live registry truth source だった。

## 責務境界と依存 edge の判断

選択した境界:

- analyzer dispatch は direct adapter ではなく
  `synvelis-automation::AnalyzerRegistry::analyze_described` を通す。language /
  capability / contract-version resolution を app composition へ複製しない。
- native adapter は completion capability を有効化した実
  `synvelis-script-luau::LuauAnalyzer::connect(true)`。`LuauPortAnalyzer`、
  fixture closure、external `luau-lsp`、外部 process fallback は使わない。
- production model は live discovery registry -> canonical surface -> model ->
  bindings の capture に由来する。fixture snapshot、hand-written surface、空 model
  は使わない。
- truth assembly の第二実装を避けるため、既存 production ownerである
  `synvelis-cli::host` に durable session store を開かない
  `capture_discovery_script_stack` を分離し、CLI boot と native composition が同じ
  `compose_discovery_gateway` を共有する。

Coordinator への truth source owner 質問は回答が得られず、Coordinator 停止の
status mail により自分で決定することが指示された。`synvelis-app -> synvelis-cli`
は GUI app から CLI crate への依存に見える layering 残件だが、fixture/copied
engine assembly を production に入れない保守的判断として採用した。恒久的な shared
composition crate/gateway 側への再配置は Coordinator 統合時の判断残件とする。
追加した内部 edge は `synvelis-app -> synvelis-automation`、`synvelis-app ->
synvelis-cli`、`synvelis-app -> synvelis-script-luau`。`Cargo.lock` 差分は
synvelis-app dependency list のこの 3 edge のみで、外部依存追加・外部依存更新・
ruviform pin 更新はない。

## 実装 verdict

| 項目 | 結果 | 証跡 |
| --- | --- | --- |
| production composition injection | Pass（headless composition） | `compose_app` が `NativeShell::new` 前に `compose_script_editor_authority` を注入。通常 path と `rvf.uitest.v1` path は同じ `compose_app` を共有。 |
| real native analyzer provenance | Pass | regression test で `analyzer_id == "luau-analysis"`、`impl_version` が `synvelis-adapter/` prefix。`fixture`/`synvelis-luau-port` ではない。 |
| live public API completion | Pass | `local f = synvelis` の `synvelis*` completion labels が document API rows の invocable public entries から導いた generated function 集合と一致。Hidden/non-invocable は出ない。 |
| native type diagnostic / revision echo | Pass | `local x: number = "text"` に type diagnostic。completion/diagnostic row は current revision を echo。 |
| 未登録言語 | Pass | Rhai document は runtime composition 成功と独立に typed `AnalyzerError::Unavailable` / status `Unavailable`。 |
| owner-thread / type-definition snapshot | Implemented（設計証拠） | connect/register/analyze は owner thread の同期 closure。model/stub は authority 構築時 snapshot に pin。runtime update path は導入せず残件。これは独立した runtime/形式検証の Pass ではない。 |

## Regression test

`mise run test synvelis-app --test sv274_native_analyzer_composition`（Windows,
exit 0）: 2 passed / 0 failed / 0 ignored。初回は native analyzer が generated
definition completion を `generated-function` ではなく Luau `binding` kind で返す
ことを観測し、oracle を `synvelis*` label 集合と invocable public rows の比較へ
修正した。最終結果は実 native analyzer provenance と live public API completion を
確認する。

## canonical validation

対象は `origin/main` `a6b73aa427d01c880cc5bdeecf3d580bbe8bdc4b` を fast-forward
で取り込んだ working tree + 本 slice diff。最終 commit SHA は PR 本文に記録する。
ここには実走したコマンドだけを記録し、未実施を Pass にしない。広い lane の一部は
fast-forward 前に開始したが、incoming diff は sv115 docs/evidence のみで Rust/code
入力を変えない。focused regression、uitest、workspace、full `synvelis-app` test、
native build は fast-forward 後にも再実行した。

| lane / command | exit | verdict |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | InfrastructureFailure: Windows 引数長 `os error 206` で rustfmt 起動前に失敗。workspace Pass としない。既存の同型 InfrastructureFailure と同じ環境起因であり、format 差分検出ではない。 |
| `mise exec -- cargo fmt -p synvelis-app -p synvelis-cli -p synvelis-script-luau -p synvelis-automation -- --check` | 0 | Pass（補助証拠。canonical = mise であり、workspace `fmt-check` の代替とは呼ばない） |
| `mise run test synvelis-app --test sv274_native_analyzer_composition` | 0 | Pass。fast-forward 後の focused regression で 2 passed / 0 failed。 |
| `mise run check synvelis-app` / `mise run lint synvelis-app` / `mise run test synvelis-app` | 0 / 0 / 0 | Pass。full test は fast-forward 後の再実行で 559 passed / 0 failed / 47 ignored。ignored は Pass に数えない。 |
| `mise run check-app-native` / `mise run lint-app-native` / `mise run build-app-native` | 0 / 0 / 0 | Pass。build は fast-forward 後にも exit 0。cold build 初回は診断なし rustc exit 1 の InfrastructureFailure だったが、無変更 retry と post-merge rerun は成功した。 |
| `mise run check-app-gpui` / `mise run lint-app-gpui` / `mise run test-app-gpui` | 0 / 0 / 0 | Pass。GPUI-simulated lane 582 passed / 0 failed / 47 ignored。`gpui_script_editor_production_path_semantic_scenario` と本 regression test を含む。real OS/pixel pass ではない。 |
| `mise run check-app-uitest` / `mise run lint-app-uitest` / `mise run test-app-uitest` | 0 / 0 / 0 | Pass。lint/test は fast-forward 後 lane で 567 passed / 0 failed / 47 ignored。外部制御 runtime behavior の real GUI 受入ではない。 |
| `mise run check synvelis-script-luau` / `mise run lint synvelis-script-luau` / `mise run test synvelis-script-luau` | 0 / 0 / 0 | Pass。36 passed / 0 failed。 |
| `mise run check synvelis-automation` / `mise run lint synvelis-automation` / `mise run test synvelis-automation` | 0 / 0 / 0 | Pass。190 passed / 0 failed。 |
| `mise run check-cli` / `mise run lint-cli` / `mise run test-cli` / `mise run build-cli` | 0 / 0 / 0 / 0 | Pass。46 passed / 0 failed。`cli_analyze` は live registry stub/native analyzer 10 test を含む。 |
| `mise run check synvelis-workspace` / `mise run lint synvelis-workspace` / `mise run test synvelis-workspace` | 0 / 0 / 0 | Pass。fast-forward 後 lane で 546 passed / 0 failed / 1 ignored。 |
| `mise run check-headless-deps` | 0 | Pass。12 headless crates に GUI framework dependency なし。 |
| `mise run check-ruviform-rev` | 0 | Pass。初回は worktree コピーされた ignored vendor が stale で fail したため `mise run sync-ui-deps` を実行し、同一 lock rev `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677` で REV match。ruviform pin 更新ではない。 |
| `mise exec -- prek run --all-files` / changed-files explicit run | 0 / 0 | Pass。new docs/evidence は BOM なし LF へ正規化済み。 |

## pstack Verification 分類

- Runtime Verification: 上表の canonical executable lane と focused regression test。
  実施したものだけを Pass とする。
- Formal Verification: NotRun/NotApplicable。形式的証明は実施していない。canonical
  test を formal proof と呼ばない。
- pstack GUI runtime drive / independent review: NotRun。本 slice は production
  composition の headless regression evidence であり、real GUI/pixel/IME evidence
  ではない。

## NotRun / Deferred / 残件

| 項目 | 状態 | 理由 / 所有 gate |
| --- | --- | --- |
| 実 Editor widget、IME、Focus、Undo、DPI、pixel/golden、real OS GUI | NotRun/Deferred | synvelis#114/#267。本 slice は analyzer composition のみ。 |
| registry/model runtime update path | NotRun/Deferred | 本 slice は composition-time static snapshot。更新経路導入時は analyzer/authority 再構成または typed error を設計する。 |
| docker、macOS/Linux、3OS、`*-full`、`*-msrv`、`test-rt`、real-os-scenario、pixel/golden | NotRun/Deferred | 本 slice Required に含めない。Daily Full CI / OS / 配布 gate。 |
| docs index | NotRun（Worker 非担当） | Coordinator が統合時に整備する。 |
| 統合検証 | NotRun（Worker 非担当） | merge 後の対象 main SHA の必須 CI を Coordinator が確認する。 |

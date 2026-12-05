# SV-SCRIPT-04 Script Editor — Case 台帳 (Issue #274 headless slice)

作成: 2026-11-14 / branch: `scarecrow173/sv274-script4`
対象: `crates/synvelis-automation/src/analyzer.rs`・
`crates/synvelis-workspace/src/script_editor.rs`・
`crates/synvelis-app/src/script_editor.rs`・
`crates/synvelis-theme/src/status.rs` と対応 test

語彙は POLICIES.md §2/§3 に従う。**headless/fake driver の Pass は
実機 Pass ではない**。実機未検証項目は Case ID 付きで
NotRun/Deferred として記録する。当初の headless slice では
`crates/synvelis-script`・`crates/synvelis-gateway`・
`crates/synvelis-cli`・`assets/` を変更しなかった。後続 NR-03/NR-08 では
CLI analyzer verb と discovery truth consumer relocation のために
`crates/synvelis-cli` / `crates/synvelis-automation` を変更するが、
`crates/synvelis-script` / `crates/synvelis-gateway` / `assets/` は
NR-08 の変更範囲外である。

検証環境: Windows 11 (x86_64)、rustc は `mise` 管理
toolchain。canonical 検証は `mise run` レーン（PR 本文に記録）。

後続の native analyzer 接続と、実 CLI の検証は
[native Luau analyzer の検証台帳](issue-274-native-luau-analyzer-ledger.md) に記録する。
以下の AC-01〜06 は当初の headless/fake 証跡であり、実 Editor の受入には用いない。

## 1. 受入条件 → Case → test → 結果

| Issue #274 受入行 | Case | 検証内容 | test / 証跡 | Expected | Observed | Result |
| --- | --- | --- | --- | --- | --- | --- |
| Synvelis公開CapabilityのLuau補完/型診断/構文診断/Unknown APIが実Editorで見える | SV274-AC-01 | Registry 解決 + port-level adapter が injected `DefinitionInjection` のみから unknown-api/wrong-arity/構文診断・prefix 補完を返し、document が行として保持、ViewSpec が tables として投影 | `synvelis-automation/tests/script_analyzer.rs` 全 12 件、`synvelis-workspace/tests/script_editor.rs` の `accepted_result_projects_rows_and_ready_status`、`synvelis-app/tests/svscript04_script_editor.rs` の `populated_state_projects_status_source_and_tables` | typed `Diagnostic`/`Completion` が `source_revision` 付きで返り、Hidden/Retired/Disabled は診断・補完のいずれにも「存在」として現れない | 28 headless tests pass。`synvelisHiddenOp`/`synvelisLegacyOp`/`synvelisOldOp`/`synvelisWrongVer` は unknown-api、補完候補に出ない | **Pass（headless）**。実 Editor 描画は SV274-NR-01 Deferred |
| Registryの更新・Version変更で生成型が更新され、Hidden/Retiredの漏洩やstale補完がない | SV274-AC-02 | model/stub digest pin と `SourceRevision` の二重照合で digest drift・revision 遅延を `StaleResult` reject。verdict 投影は `ScriptApiModel` 由来のみで Hidden 非投影 | `definition_digest_drift_rejects_in_flight_result`・`delayed_result_is_rejected_as_stale`・`api_projection_shows_verdicts_and_never_leaks_hidden`・`analyze_source_never_becomes_execution_authority` | digest drift / stale revision は破棄、verdict は invocable/disabled/retired/unsupported-version を区別、hiddenOp は行に出ない | 全 case pass。registry snapshot 更新→新 `DefinitionInjection`→pin 差分で reject を確認 | **Pass（headless）** |
| Source revision 遅延応答/IME/2Window/Focus/Undo/DPIをGUI Fixtureと実OS Gateで区別して検証する | SV274-AC-03 | 遅延非同期結果の consumer-side stale reject（F-14）を headless fixture で検証。IME/2Window/Focus/Undo/DPI/pixel は実 OS Gate | `delayed_result_is_rejected_as_stale`・`unsolicited_result_is_rejected`・`edit_bumps_revision_and_marks_dirty` | revision 不一致・非要求結果は `StaleResult`/`UnsolicitedResult` で破棄、edit で Dirty | 全 case pass（headless）。IME/2Window/Focus/Undo/DPI/pixel は **NotRun**（SV274-NR-01） | **Pass（headless）/ NotRun（実 OS Gate）** |
| 未提供AnalyzerはUnsupportedと表示し、Runtime自体の起動可否とは区別する | SV274-AC-04 | 未登録言語→`Unavailable`、未 advertise capability→`Unsupported`、contract version 不一致→`VersionMismatch` を registry が typed error で返し、document status が `Unavailable`/`Unsupported`/`Rejected` を区別表示 | `registry_unregistered_language_is_unavailable`・`registry_rejects_unadvertised_capabilities`・`registry_rejects_contract_version_mismatch`・`analyze_source_unregistered_language_is_typed_unavailable`・`apply_error_maps_typed_vocabulary` | silent skip/成功扱いなし。status は runtime 起動可否と別軸 | 全 case pass。Rhai/YAML 等未登録言語は `AnalyzerError::Unavailable`、`Unsupported{capability}` は status へ写像 | **Pass（headless）** |
| GPUI型/Native FFI/VM型を共通ViewSpecへ漏らさず、外部luau-lsp常駐・追加インストールなしで動く | SV274-AC-05 | `synvelis-app::script_editor` の公開 signature が `ruviform_ui::view` + `synvelis_workspace` 型のみ。analyzer は in-process port 契約 | `synvelis-app/tests/svscript04_script_editor.rs` 全 8 件 + `cargo check` の依存木確認 | GPUI/OS/Native/VM 型が spec/read model に出ない、外部プロセス不要 | 8 tests pass。spec は `ComponentSpec::{Label,Table,Button,Panel}` のみ、mount は `ViewHost`+`AttachEpochAllocator` | **Pass（headless）**。実 FFI bridge 結合は SV274-NR-02 Deferred |
| Mock・Real GPUI・実OSのEvidenceを分離しNotRunをPassとしない | SV274-AC-06 | 本台帳で headless Pass と実機 NotRun/Deferred を Case ID で分離 | 本ファイル §1/§3 | fake/headless と real GPUI/実 OS が別行・別 Case ID | 分離記録済み | **Pass（headless）** |

## 2. Case 詳細（headless 実施分）

| Case | crate::test | 状態 | 備考 |
| --- | --- | --- | --- |
| SV274-T-01 | `synvelis-automation::script_analyzer` 全 12 test | Pass | registry 解決行列・Luau adapter 診断/補完・headless 入口・非実行権限 |
| SV274-T-02 | `synvelis-workspace::script_editor` 全 8 test | Pass | document lifecycle・stale/digest reject・verdict 投影・ViewState serde |
| SV274-T-03 | `synvelis-app::svscript04_script_editor` 全 8 test | Pass | decode matrix・fail-closed spec・mount smoke |
| SV274-T-04 | `synvelis-theme` status module test | Pass | 新規 `StatusTone` token path・label 写像 |
| SV274-T-05 | `cargo fmt --all --check` + `cargo clippy --locked --all-targets`（対象 4 crate） | Pass | fmt 適用済み、warning 0（canonical `mise run` 結果は PR 本文） |

## 3. NotRun / Deferred 対応表

| Case | 内容 | 状態 | Required/Deferred | 後続 gate / 必要ファイル |
| --- | --- | --- | --- | --- |
| SV274-NR-01 | 実 GPUI Script Editor（テキスト編集 widget・IME・2Window・Focus・Undo・DPI・pixel）と実 OS 受入 | **NotRun** | Required（GUI-L2）だが本スライスは headless-first | synvelis#114/#267。`ComponentSpec` にテキスト編集 kind が無いため real lane で Ruviform 側 component 追加が前提になり得る |
| SV274-NR-02 | 実 Luau.Analysis Native Bridge（ruviform#560）結合・mlua 同一バイナリ・3OS Native Link/配布・外部 luau-lsp 非依存の実配布検証 | **Pass（Windows headless 結合）**、3OS・配布は **NotRun** | Deferred（3OS・配布 gate） | [別台帳](issue-274-native-luau-analyzer-ledger.md) に adapter/CLI の実環境テストを記録。実 Editor・配布は別 gate。 |
| SV274-NR-03 | `synvelis-cli` への Script Analyzer verb 配線（headless CLI 入口の製品配線） | **Pass（Windows headless）** | 本 slice（`issue-274-cli-script-analyze`）で `script analyze --file` を実配線 | `issue-274-cli-script-analyze-ledger.md` — 実バイナリ E2E 9 tests pass |
| SV274-NR-04 | `SynvelisApp` / `NativeShell` の Script Editor dock・mount 配線 | **Pass（Windows headless fixture）**、実 GUI は **NotRun** | Required（配線）、実 GUI 受入は NR-01 | [Composition の検証台帳](script-editor-wiring-ledger.md) |
| SV274-NR-05 | `assets/themes/synvelis-{dark,light}.dtcg.json` の `color.status-*` token 値 | **Pass（token 契約）**、実 GUI は **NotRun** | Required（token 契約） | [PR 470](https://github.com/scarecrow173/synvelis/pull/470) の [theme parity 台帳](../sv266/theme-parity.md) |
| SV274-NR-06 | `gpui-test` feature の GPUI Semantic scenario への Script Editor surface 追加 | **Pass（GpuiSimulated semantic）**。実 OS/pixel/IME/Focus/Undo/DPI は **NotRun** | Deferred だった NR-06 を 2026-12-05 slice で実施。semantic pass は real OS/pixel pass に昇格しない | [GPUI semantic scenario ledger](script-editor-gpui-scenario-ledger.md)。canonical `mise run check-app-gpui`/`lint-app-gpui`/`test-app-gpui` の結果は同 ledger |
| SV274-NR-07 | Rhai analyzer（および Yaml workflow 言語）の実装 | **NotRun** | Deferred（本スライスは Luau analyzer のみ。未登録言語は typed `Unavailable` で fail-closed） | 言語別 analyzer slice。`AnalyzerRegistry` は登録のみで解決ロジックは言語非依存 |
| SV274-NR-08 | production `synvelis-native` composition への real native Luau analyzer injection | **Pass（Windows headless composition regression）**。実 Editor widget/実 OS/pixel/IME は **NotRun** | 本 slice（`feat/274-native-analyzer-composition`）で production composition path を接続し、needs-fix round で truth assembly owner を `synvelis-automation` へ移設。GUI 受入には昇格しない | [native analyzer composition ledger](native-analyzer-composition-ledger.md)。runtime registry/model update path は残件 |

## 4. 補足

- `synvelis-app` は `synvelis-gateway`/`synvelis-script` に
  直接依存しない。NR-04 の既存 app fixture では `synvelis-workspace` の
  authority seam に分析器の fixture を設定し、投影を検証する。NR-08 の
  production composition では fixture ではなく、`synvelis-automation` の
  live discovery capture API（app 向けには narrow model truth）、
  `AnalyzerRegistry`、実 `synvelis-script-luau::LuauAnalyzer` を束ねる。
  `synvelis-cli` への production dependency はない。注入された定義の扱いと
  stale reject の詳細は workspace の文書モデルで検証する。
- analyzer 成功は実行権限を生まない: `ScriptApiModel` の
  `is_invocable` verdict と stub 内容は analysis 結果と独立に
  保たれ、Hidden/Retired/Disabled/Planned/Unknown/非対応
  version の API は診断・補完・verdict 行のいずれにも
  「呼べる」形では現れない。
- `StatusTone::of_label` が裸の `"information"`/`"warning"`/
  `"error"` を diagnostic tone へ写す変更は、同名 generic label
  の既存利用を grep で確認した上で追加（衝突なし）。

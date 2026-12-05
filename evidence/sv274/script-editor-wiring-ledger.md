# SV274-NR-04 Script Editor 配線の検証台帳

- 対象: Synvelis PR の差分。ベース `9623a646fcf1f6de609fa75e7208c6b669712d65`、Ruviform `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7`。
- 環境: Windows 11 x86_64 build 26300、mise 管理の Rust 1.99.1。
- 仕様: [SV-SCRIPT-04 test spec](../../docs/test-specs/sv-script-04-script-editor.md#sv274-nr-04-composition-と-dock)。

| Case | 要求状態 | 観測 | 結果 |
| --- | --- | --- | --- |
| SV274-NR-04-A | Required | `sv274_script_editor_wiring::open_mount_select_toggle_analyze_and_close_share_the_service_path`: open 直後は detached、`Ready` 後は docked。選択・切り替え・解析後も同じ attach epoch。解析要求は 1 回で source・revision・cursor・モデル由来の定義を確認。close で dock と fake window が消え、同じ ID の再利用もない。 | Pass（FakeDriver + ViewHost） |
| SV274-NR-04-B | Required | `sv274_script_editor_wiring::absent_authority_is_visible_and_analyze_does_not_succeed`: `unavailable` の失敗応答と同じ状態ラベルを確認。 | Pass（headless） |
| SV274-NR-04-C | Required | `sv274_script_editor_wiring::stale_and_unsupported_outcomes_refresh_the_mounted_spec`: revision 不一致と capability 不足はいずれも失敗応答となり、spec の状態を個別に更新。 | Pass（headless） |
| SV274-NR-04-D | Required | `synvelis-workspace` の `script_editor::editor_authority_dispatches_through_registry_without_runtime`: `AnalyzerRegistry` と `LuauPortAnalyzer` で、注入された定義に基づく引数個数の診断と、未登録言語の `Unavailable` を確認。 | Pass（headless） |
| SV274-NR-04-E | Required | `sv274_script_editor_wiring::successful_action_result_is_an_applied_receipt_and_keeps_selection`: 成功 action Result の `status` は receipt 語彙 `applied`、analyzer 状態は `analyzer_status`。実 wire Result を `ViewHost::deliver_event` へ渡すと row selection が rollback せず `CommandPhase::Applied`。 | Pass（FakeDriver + ViewHost、2026-12-05 追加分） |
| SV274-NR-01 | Required（Windows GUI-L2） | 実ウィンドウの描画、フォーカス、編集 widget、IME、Undo、DPI、ピクセルは測定していない。 | NotRun |
| SV274-NR-06 | Deferred（GPUI semantic scenario、2026-12-05 slice で実施） | `scenario_gpui::gpui_script_editor_production_path_semantic_scenario` と `gpui_script_editor_typed_failure_projection` で production op path・semantic intents・spec refresh・typed failure を検証。実 OS/pixel/IME は対象外。詳細は [GPUI semantic ledger](script-editor-gpui-scenario-ledger.md)。 | Pass（GpuiSimulated semantic）/ NotRun（real OS・pixel・IME） |
| SV274-NR-02 の配布残件 | Deferred | 3 OS の native link・配布、および本番 Editor への analyzer/model 注入は未検証。 | NotRun |

`check-app-native` は native 構成の型チェックであり、実ウィンドウの表示や
分析器の利用を検証しない。標準 native 構成は authority 未設定のままである。

| コマンド | 結果 |
| --- | --- |
| `mise run check synvelis-app` / `mise run check synvelis-workspace` | Pass |
| `mise run lint synvelis-app` / `mise run lint synvelis-workspace` | Pass |
| `mise run test synvelis-app` | Pass: 518 passed、34 ignored |
| `mise run test synvelis-workspace` | Pass: 536 passed、1 ignored |
| `mise run check-app-native -- --locked` | Pass（`native`、全ターゲットの型チェック） |
| `mise run fmt-check` | Windows の引数長制限で `os error 206`。変更対象の package に限定した `mise exec -- cargo fmt -p synvelis-app -p synvelis-workspace -p synvelis-automation -- --check` は Pass。 |

ignored ケースは Pass に含めない。

# CTL-02 parameter notice からの自動同期（consumer half）

Windows x64 (NT 10.0.26300.0)。検証対象は本ブランチの code head `c3d8098a76ce6d8d6b9a683c29bb9920d3d280b5`（base `231b8eff` = PR #959 merge、Ruviform resolved `202b560c`）。本 slice は Issue #122 の監査で特定した残件「parameter notice からの自動同期」（`docs/impl/ir/ctl-02-param-snapshot-consumer.md` 残件）を、consumer 側の最小 coherent slice として実装した。初版（`4ac6033e`+`04fb435a`）に対するレビュー指摘 3 件 — pump 順序、API additive 化、evidence の head 束縛 — を受けた rework であり、lane 結果・log hash はすべて修正後の head に対して再生成した。

## 監査で特定した gap

upstream（ruviform `202b560c`）は `PluginHost::drain_param_notices` で plugin→host の `ParamNotice` を drain し、structural な `RescanRequested`（`ALL`/`RELOAD`/`IO`/`OTHER` 等の保守的判定、`VALUES`/`INFO`/`TEXT`/`LATENCY`/`MIDI_CC`/`KEYSWITCH` は非 structural）を instance の `ParameterGenerationTracker` に `Invalidated` として記録する。しかし synvelis production では同 verb の呼び出しが plugin-state restore 系（`composition.rs` の `stop_apply_and_drain` / `restore_plugin_state_quiesced`）に限られ、周期制御の drain（`PluginReportDrain::drain` → `drain_output_reports` + `drain_process_outcomes`）は param notice を一切 drain しなかった。

結果として、再生中に plugin が structural rescan を要求しても tracker は `Current` のまま残り、consumer の `query()` は旧世代を返し続ける。旧 capability token は書き込み可能なまま、plugin 側で再利用された raw `ParamId` への `ParamValue` 配信を止める経路が成立しない — Issue #122 AC2「新旧 Graph/Plugin 能力間で古い Raw ParamID が再使用されても誤対象配送ゼロ」の consumer 側不変条件に対する実装 gap であった。

## 実装した slice

- `RoutingControlDispatch::drain_param_notices`（`crates/synvelis-player/src/routing_control.rs`）: `drain_output_reports` と同じ generation/active-generation gate と host-borrow seam 注入を持つ consumer half。endpoint ごとに `ParamNotice` を drain し、batch に `RescanRequested` が 1 件でもあれば当該 node の publication を再 query する。`RescanRequested` 以外の notice（`ValueChanged`/gesture/preset/flush/clear/drop）は upstream が invalidation しないため snapshot query を発行しない。authority 変化または sync error を検出した node は `sync()` と同じ処理 — queued write 破棄 + `refresh_surface` による binding 再評価 — を行い、`ParamNoticeDrainReport`（attached/gated/drained/unavailable/failed/notices/rescans/authority_changed/unrouted/errors）を返す。再列挙は従来どおり quiesced control plane の明示 op（`reenumerate_parameters`）に留め、drain は fail-closed までを担う。
- API は additive に保つ: `PluginReportDrain::drain` と `SessionRoutingEngine::control_drain_reports` は CTL-02 前のシグネチャ（`project` 引数なし）のまま残し、notice leg は additive な `PluginReportDrain::drain_param_notices` / `drain_with_project` と `SessionRoutingEngine::control_drain_param_notices` / `control_drain_reports_with_project` から到達する。`ReportDrainReport.param_notices` は crate-private フィールド + read-only accessor（`param_notices()`）とし、外部の struct literal 構築を壊さない。
- production の pump 順序（`ui_ops.rs` の `ui_pump`）は notice leg と report/outcome leg を分離する: `drain_control_param_notices()`（notice leg のみ）→ `pump_control()`（automation + queued fast-control の write dispatch）→ `drain_control_reports()`（output reports + process outcomes）。drain された `RescanRequested` は tick が queued/automation write を dispatch する前に parameter authority を invalidate するため、notice 到着前に queue 済みの write が stale binding/ParamId へ届く経路は閉じる。
- report/outcome leg を pre-tick に移さない理由: `record_reported` は最新の eligible ledger entry に attribution し `observations()` は last-entry-wins で、automation lane は tick ごとに新しい `Scheduled` entry を append する。full drain を pre-tick に移すと report が旧 entry に attribution された直後に同 tick の新 entry が `Reported` 状態を恒久的に shadow し、workspace の `Reported` feed が automated target で欠損する（`pc_c4_observe_engine_wiring` の `ui_pump_drives_observation_feed` で再現確認済み）。write dispatch 前に必要なのは RescanRequested 判定だけであり、notice leg のみの pre-tick 分離で必要十分な保証が成立する。
- `syn.control.status.drain` の wire shape に `param_notices` オブジェクトを追加（`ui_ops.rs` の `report_drain_json`）。pre-tick の notice leg 結果は `last_control_notice_drain` に、post-tick の drain 結果は従来どおり `last_control_drain` に保持し、session reset で両方クリアする。
- `crates/synvelis-player/tests/ctl_02.rs` の `param_notice_drain_invalidates_authority_without_rescan` は production と同じ seam・順序 — `PluginReportDrain::drain_param_notices` を単独で呼び、続けて `dispatch.tick` — を通す。fixture plugin が `RescanRequested{ALL}` を発行した状態で、明示的な `reenumerate_parameters` なしに status が `Invalidated`、queued write 破棄、binding 消失、tick が write を plugin へ 1 件も配信しないこと（順序が逆なら配信され fail する discriminating assertion）、後続 write が `Blocked(Lowering)` になることを検証。2 回目の drain で既 `Invalidated` のまま新たな authority 変化を報告しないことも確認した。

## 検証記録

| コマンド | Exit | 結果 | raw log (SHA-256) |
|---|---:|---|---|
| `mise run fmt-check` | 0 | Pass | `fmt-check.log` `e047054ca91f0b1d77ea02ad2c4402729d93d24eea98adcbab9831feb60f09dc` |
| `mise run check synvelis-player` | 0 | Pass | `check-player.log` `5f460745d6127d0d91b2ff38473a20fbd25bb4274df85572f7b31d5b2dbfd28f` |
| `mise run lint synvelis-player` | 0 | Pass | `lint-player.log` `5b46690551c924e84e91ee81c2d3264e711e446a22ea0a158a90a7f08f0ba821` |
| `mise run check synvelis-app` | 0 | Pass | `check-app.log` `f6234cdfa5f199c19b20ce022c46009621e512c9c38b9510590a85e44cd44931` |
| `mise run lint synvelis-app` | 0 | Pass | `lint-app.log` `043105e09ba962059a43176177f0f3555b0e67911bfe46cc770ad5f616681113` |
| `mise run test synvelis-player` | 0 | Pass（64 binaries 416 tests、`ctl_02` 6/6 を含む） | `test-player.log` `1e288f92c9763f46e8601b9b4cfc3b469449972a0fc92717e6de2706508e4770` |
| `mise run test synvelis-app` | 0 | Pass | `test-app.log` `abbd1fbae5d0d6b4921dd9426094656617696368b86a595136284f4412c663fe` |
| `mise run test-rt` | 0 | Pass（workspace `rt_` filter、406 result 行） | `test-rt.log` `129ea48658a3a3dd7f01756323ad53eb55082acfb426cb5162c51a0c7f62fae2` |

raw log は `evidence/sv122/param-notice-autosync/` に保存し、SHA-256 は上表の値である。lane は head `c3d8098a` の内容に対して実行した: fmt-check と app 側の check/lint/test/test-rt は当該 head の tree で実行し、player 側 lane は直前の amend（`ui_ops.rs` の doc-comment のみの差分、`crates/synvelis-player/` は両 commit で同一内容）の前に実行されたため、その結果はそのまま head に束縛される。`control_drain_reports_with_project` を使う `tim03_l1_*` 系テスト 8 箇所は artifact-dependent L1 lane で本環境では compile 検証のみ（ignored）。app 側の production 経路（`drain_control_param_notices` → `pump_control` → `drain_control_reports`）は `pc_c4_drain_composition` / `pc_c4_observe_engine_wiring`（`ui_pump_drives_observation_feed` を含む 4/4）等で回帰確認済み。

## NotRun

実 plugin ABI（CLAP/VST3 out-of-process）での自発的 rescan notice → production drain の end-to-end lane、実 GUI-L2、EXT-L3、2Window、Realtime/Offline parity、AudioLens 非回帰、PC-C6/SF-06 domain oracle、output Reported、3OS は `NotRun` のまま。self-rescan を自発的に発行する fixture が存在しないため、app 経路の notice 伝播は composition seam の配線検証に留まる。structural invalidation が起きた後の再列挙（quiesced scan）の自動化は本 slice の範囲外であり、引き続き明示的 control-plane op が必要である。

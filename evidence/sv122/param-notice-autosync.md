# CTL-02 parameter notice からの自動同期（consumer half）

Windows x64 (NT 10.0.26300.0)。検証対象は本 worktree の未 commit 差分（base `231b8eff` = PR #959 merge、Ruviform resolved `202b560c`）。本 slice は Issue #122 の監査で特定した残件「parameter notice からの自動同期」（`docs/impl/ir/ctl-02-param-snapshot-consumer.md` 残件）を、consumer 側の最小 coherent slice として実装した。

## 監査で特定した gap

upstream（ruviform `202b560c`）は `PluginHost::drain_param_notices` で plugin→host の `ParamNotice` を drain し、structural な `RescanRequested`（`ALL`/`RELOAD`/`IO`/`OTHER` 等の保守的判定、`VALUES`/`INFO`/`TEXT`/`LATENCY`/`MIDI_CC`/`KEYSWITCH` は非 structural）を instance の `ParameterGenerationTracker` に `Invalidated` として記録する。しかし synvelis production では同 verb の呼び出しが plugin-state restore 系（`composition.rs` の `stop_apply_and_drain` / `restore_plugin_state_quiesced`）に限られ、周期制御の drain（`PluginReportDrain::drain` → `drain_output_reports` + `drain_process_outcomes`）は param notice を一切 drain しなかった。

結果として、再生中に plugin が structural rescan を要求しても tracker は `Current` のまま残り、consumer の `query()` は旧世代を返し続ける。旧 capability token は書き込み可能なまま、plugin 側で再利用された raw `ParamId` への `ParamValue` 配信を止める経路が成立しない — Issue #122 AC2「新旧 Graph/Plugin 能力間で古い Raw ParamID が再使用されても誤対象配送ゼロ」の consumer 側不変条件に対する実装 gap であった。

## 実装した slice

- `RoutingControlDispatch::drain_param_notices`（`crates/synvelis-player/src/routing_control.rs`）: `drain_output_reports` と同じ generation/active-generation gate と host-borrow seam 注入を持つ consumer half。endpoint ごとに `ParamNotice` を drain し、batch に `RescanRequested` が 1 件でもあれば当該 node の publication を再 query する。`RescanRequested` 以外の notice（`ValueChanged`/gesture/preset/flush/clear/drop）は upstream が invalidation しないため snapshot query を発行しない。authority 変化または sync error を検出した node は `sync()` と同じ処理 — queued write 破棄 + `refresh_surface` による binding 再評価 — を行い、`ParamNoticeDrainReport`（attached/gated/drained/unavailable/failed/notices/rescans/authority_changed/unrouted/errors）を返す。再列挙は従来どおり quiesced control plane の明示 op（`reenumerate_parameters`）に留め、drain は fail-closed までを担う。
- `ReportDrainReport.param_notices` に同 report を同梱し、`PluginReportDrain::drain` が output reports・process outcomes・param notices の 3 leg を 1 pass で実行する。`project` は notice leg の authority-change 処理に必要なため `PluginReportDrain::drain`・`SessionRoutingEngine::control_drain_reports`・`SynvelisApp::drain_control_reports` のシグネチャに追加した（`control_tick`/`control_fast_control` と同じ caller-supplied project 規約）。
- `syn.control.status.drain` の wire shape に `param_notices` オブジェクトを追加（`ui_ops.rs` の `report_drain_json`）。
- `crates/synvelis-player/tests/ctl_02.rs` に `param_notice_drain_invalidates_authority_without_rescan` を追加: 実 `PluginHost` + fixture plugin が `RescanRequested{ALL}` を発行した状態で `dispatch.drain_param_notices` を呼び、明示的な `reenumerate_parameters` なしに status が `Invalidated`、queued write 破棄、binding 消失、後続 write が `Blocked(Lowering)` になることを検証。2 回目の drain で既 `Invalidated` のまま新たな authority 変化を報告しないことも確認した。

## 検証記録

| コマンド | Exit | 結果 | raw log (SHA-256) |
|---|---:|---|---|
| `mise run fmt-check` | 0 | Pass | `fmt-check.log` `e047054ca91f0b1d77ea02ad2c4402729d93d24eea98adcbab9831feb60f09dc` |
| `mise run check synvelis-player` | 0 | Pass | `check-player.log` `1050d3edac17e6da4cbf79b2b92583811be6470034d35daac1965440c5797eef` |
| `mise run lint synvelis-player` | 0 | Pass | `lint-player.log` `4c03ed946610e204fbe98102e2dbc5dd31f019ab3a393b1a633a1e0b92bc65db` |
| `mise run check synvelis-app` | 0 | Pass | `check-app.log` `b91f14a3bfd1d962908432c5111b92f0bb478f1df0141dd92787ed19d643f66b` |
| `mise run lint synvelis-app` | 0 | Pass | `lint-app.log` `fa24885e282ee07bbcaf61fadb2ce3fa284b01b9e12670e005ab7cb507306ede` |
| `mise run test synvelis-player` | 0 | Pass（64 binaries、`ctl_02` 6/6 を含む） | `test-player.log` `329214bae187932430d0ebefcc562b48c1dd275bc8ebae6f9f1f3f0df1877f2b` |
| `mise run test synvelis-app` | 0 | Pass（92 binaries） | `test-app.log` `b1f1957f783ecfc88bc44bf5bab6c6aa63527f0770129112a655360240752a44` |
| `mise run test-rt` | 0 | Pass（workspace `rt_` filter、406 result 行） | `test-rt.log` `cc1c3209c90d463aa3f912252ef5544d7a87c308798f2eb37c4535902ab6ce57` |

raw log は `evidence/sv122/param-notice-autosync/` に保存し、SHA-256 は上表の値である。`control_drain_reports` のシグネチャ変更に伴い `tim03_l1_*` 系テスト 8 箇所の呼び出しを project 引数付きに更新したが、これらは artifact-dependent L1 lane で本環境では compile 検証のみ（ignored）。app 側の production 経路（`drain_control_reports` → `control_drain_reports` → `PluginReportDrain::drain`）は既存の `pc_c4_drain_composition` / `pc_c4_06_control_op_surface` 等で回帰確認済み。

## NotRun

実 plugin ABI（CLAP/VST3 out-of-process）での自発的 rescan notice → production drain の end-to-end lane、実 GUI-L2、EXT-L3、2Window、Realtime/Offline parity、AudioLens 非回帰、PC-C6/SF-06 domain oracle、output Reported、3OS は `NotRun` のまま。self-rescan を自発的に発行する fixture が存在しないため、app 経路の notice 伝播は composition seam の配線検証に留まる。structural invalidation が起きた後の再列挙（quiesced scan）の自動化は本 slice の範囲外であり、引き続き明示的 control-plane op が必要である。

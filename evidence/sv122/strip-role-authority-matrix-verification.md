# SV122 strip role authority matrix verification

## 対象と slice 境界

- 対象: `feat/122-strip-role-authority-matrix`、issue `scarecrow173/synvelis` `#122` の partial slice。
- 対象 role: Fader / Pan / Mute / Solo / SendLevel。
- 測定境界: headless project/controller matrix、`syn.control.*` endpoint matrix、driver-neutral Mixer binding adapter。実 GUI-L2、実画素、実入力、full mixer visual redesign、AudioLens、2Window、Realtime/Offline、PC-C6/SF-06 independent oracle は対象外。

## 設計: Pan first explicit use

- Pan は `STRIP_SEED_ROLES` に追加していない。missing Pan は lowering で unity bypass `[gain, gain]`、canonical center `0.5` は constant-power law で `[0.707, 0.707]`（約 -3 dB）になるため、seed すると既存 strip を再 gain する。
- 初回明示利用は production `ProjectOp::SetStripPan { strip_id, pan }`。未登録なら同じ atomic op 内で `strip_channel_target` の canonical spec（`Strip` owner、`Pan` role、`Continuous`、`Linear`、`ProjectMusical`、`capability: None`）を登録し、authored base を書く。Undo では target 登録ごと 1 操作として戻り、Redo では同じ canonical `ParameterTargetId` が復帰する。
- discovery/subscription/listing は mutation しない。adapter は登録済み canonical target を owner+role から discover し、未登録 Pan を勝手に materialize しない。
- fixture からの手動 `AddParameterTarget` は製品挙動証拠に使っていない。`pc_c4_06_control_op_surface.rs` の Pan topology は production `SetStripPan` で登録する。

## Matrix coverage

`crates/synvelis-project/tests/ctl_02.rs::five_role_matrix_keeps_one_target_identity_through_write_history_reload_and_automation` は 5 role について以下を通す。

1. production `ProjectOp::SetParameterBase` による write/commit。
2. `evaluate_control` による persisted base readback。
3. project Undo/Redo。
4. `InMemoryStore` Save/Reload。
5. production `AddAutomationLane` / `WriteAutomationRegion` による automation lane evaluation と reload。

canonical `ParameterTargetId` は lane `target` と `send.gain_target` reference をまたいで変わらない。strip/send struct に gain value の第二正本はなく、persisted value は control target の `base` と automation seriesだけである。

`crates/synvelis-app/tests/pc_c4_06_control_op_surface.rs::five_role_endpoint_matrix_survives_history_and_reload` は同じ 5 role を `syn.control.subscribe` / `syn.control.dispatch` gesture で書き、receipt `applied`/`base edit`、fresh subscription projection readback、`syn.project.undo`/`redo`、`syn.project.save`/`reload`、reload後 remount/subscription projection、`syn.control.targets` listingを確認する。topology setup と測定 gesture は分離し、測定 gesture は endpoint 経路だけである。

SendLevel regression は既存の send create failure / orphan target なし / 正当な 1 Undo tests（`failed_send_create_leaves_project_and_undo_untouched`、`failed_multi_edit_send_create_leaves_no_orphan_target`、`send_create_commits_gain_target_in_one_undo`）を matrix laneに残したままである。guard は弱めていない。

## Driver-neutral adapter

- `MixerScreenState` は master strip Pan target（登録時）と canonical SendLevel target列を discover する。
- headless Mixer spec は `fader.pan` と `fader.send-level.<target>` を同じ tagged target id に binding し、delivery text row も同じ target に対応付ける。
- `crates/synvelis-app/tests/view_mount.rs::mixer_adapter_discovers_pan_and_send_level_targets` は production `SetStripPan` と routing transaction `CreateSend` で作った topology から adapter discovery/binding を確認する。
- Inspector の generic param row は Boolean toggle だけを Mixer 専用候補として除外し、subscription 済みの continuous Pan/SendLevel を role-neutral に扱う。値キャッシュや第二正本は増やしていない。実画素・実入力・full mixer visual redesign は行っていない。

## lease 拡張

`ProjectOp::SetStripPan` 追加による exhaustive match 適合のため、Coordinator 許可で `crates/synvelis-gateway/src/prepare.rs` のみ lease 拡張した。変更は op名と semantic facts の適合に限定し、authority matrix の正本は project/control model に残している。

## ローカル検証記録

canonical verification は mise task。以下はこの slice の最終記録であり、実行できなかったものは Pass にしない。

| command | OS | exit | result |
| --- | --- | ---: | --- |
| `mise run fmt-check` | Windows 11 | 1 | Unsupported: `cargo fmt --all` が Windows コマンド長 `os error 206` で起動失敗。補助証拠として対象 Rust file への `mise exec -- rustfmt --edition 2024 ...` は exit 0 |
| `mise run check synvelis-project` | Windows 11 | 0 | Pass |
| `mise run lint synvelis-project` | Windows 11 | 0 | Pass |
| `mise run test synvelis-project --test ctl_02` | Windows 11 | 0 | Pass（27 passed） |
| `mise run test synvelis-project` | Windows 11 | 0 | Pass |
| `mise run check synvelis-workspace` | Windows 11 | 0 | Pass |
| `mise run lint synvelis-workspace` | Windows 11 | 0 | Pass |
| `mise run test synvelis-workspace` | Windows 11 | 0 | Pass |
| `mise run check synvelis-app` | Windows 11 | 0 | Pass |
| `mise run lint synvelis-app` | Windows 11 | 0 | Pass |
| `mise run test synvelis-app --test pc_c4_06_control_op_surface --test view_mount` | Windows 11 | 0 | Pass（control op surface 10 passed / view_mount 28 passed） |
| `mise run check synvelis-player` | Windows 11 | 0 | Pass |
| `mise run test synvelis-player --test ctl_02` | Windows 11 | 0 | Pass |
| `mise run test-rt` | Windows 11 | 0 | Pass |
| `mise run check-app-native` | Windows 11 | 0 | Pass |
| `mise run lint-app-native` | Windows 11 | 0 | Pass |

補助証拠（canonical = mise）: 開発中の direct cargo test で一度 SendLevel initial value と二度目 save store shadowing の test defect を検出し、production code を変えず test を修正した。最終判定は上表の canonical mise lane。

## NotRun / Deferred

- 実 GUI-L2、実画素、実入力、OS/3OS、full mixer visual redesign: Deferred（#112/#114 gate）。
- 実 plugin ABI/OS、AudioLens、2Window、Realtime/Offline、PC-C6/SF-06 independent oracle: Deferred（#101/#103/#109/#114/#28 側 gate）。
- docs index: Coordinator が統合時に整備するため未同期。

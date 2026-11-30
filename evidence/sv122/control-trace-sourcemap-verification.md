# sv122 CTL-02 SourceMap/ControlTrace 統合 verification

収集日: 2026-05-21。対象 branch は `feature/122-control-trace-sourcemap`、検証時の code SHA は main 取り込み後の merge commit `950132d8c9df7ea816b57cb484977fb9c92c7577`（`origin/main` = `fc1a4c8f065a3fa5d7e6ae5c22b24de023f662a2`）。最終 commit にはこの検証文書と docs metadata のみが追加される。ローカル検証は変更範囲の証拠であり、統合受入は merge 後の対象 SHA に対する required CI の証拠と区別する。

## 環境

| item | value |
| --- | --- |
| OS | Microsoft Windows Version 10.0.26300.9974 |
| Rust | `rustc 1.99.1 (58cf8f9c3 2026-10-13)` |
| mise | `2026.11.2 windows-x64` |
| ruviform resolved revision | `36867defc8db395768ddf397bfe746466dcb8542`（main merge 由来） |

main merge で ruviform pin が進んだため、AGENTS.md の規約に従い `mise run sync-ui-deps` を実行し、ignored generated vendor を lock revision へ同期した（exit 0）。生成物は commit していない。

## 検証コマンド結果（canonical = mise）

| lane | command | exit | result |
| --- | --- | ---: | --- |
| fmt | `mise run fmt-check` | 0 | Pass。長パス worktreeでは Windows `os error 206` になるため、同じ HEAD を checkout した短パス worktree `G:\sv122fmt` で実行 |
| workspace check | `mise run check synvelis-workspace` | 0 | Pass |
| workspace lint | `mise run lint synvelis-workspace` | 0 | Pass |
| workspace test | `mise run test synvelis-workspace` | 0 | Pass — 43 test binaries、535 passed / 0 failed / 1 ignored |
| player check | `mise run check synvelis-player` | 0 | Pass |
| player lint | `mise run lint synvelis-player` | 0 | Pass |
| player targeted tests | `mise run test synvelis-player --test ctl_02 --test pc_c4_03_observation --test pc_c4_07_transport_observe --test pc_c6_oracle_tr_dispatch --test sf04_s2_probe_trace_bridge --test trace_c3_05 --test trace_c3_05_rt` | 0 | Pass — 7 test binaries、39 passed / 0 failed |
| app check | `mise run check synvelis-app` | 0 | Pass |
| app lint | `mise run lint synvelis-app` | 0 | Pass |
| PC-C4-06 | `mise run test synvelis-app --test pc_c4_06_control_op_surface` | 0 | Pass — 9 passed / 0 failed |
| RT contracts | `mise run test-rt` | 0 | Pass — 348 test binaries、178 passed / 0 failed / 10 ignored（`rt_` filter に一致しない test は filtered） |
| PC-C4 L1 real ABI | `mise run test-pc-c4-l1` | 0 | Pass — real ABI binding 2 passed / 0 failed、RT contract 2 passed / 0 failed（CLAP/VST3） |

生ログは ignored な `evidence/sv122/logs/final-*.log` に保存した。`test-pc-c4-l1` は既存仕様どおり `evidence/sv101/pc-c4-l1-rt-contract-{clap,vst3}.json` を現在 worktree の artifact 値で上書きするため、lease 外の tracked artifact 差分は検証後に元へ戻し、本 branch には含めない。

## 受入条件との照合

| acceptance / slice scope | evidence | result |
| --- | --- | --- |
| control op の persisted target、routing generation、delivery status、trace/probe evidence が同じ target identity で結び付く | `pc_c4_06_control_op_surface::probe_evidence_shares_delivery_trace_identity` — composite `ProbeTracePort` 経由の probe record が delivery と同じ persisted `ParameterTargetId` の `ControlTrace` に入り、wire key の project revision / graph generation が SourceMap と一致することを assert | Pass（PC-C4-06 lane） |
| routing generation / project revision republish で旧 trace key を再利用しない | `trace_key_follows_source_map_generation_and_project_revision` — topology edit 後の SourceMap generation/revision が key に反映され、旧値と異なることを assert | Pass（PC-C4-06 lane） |
| pending/blocked/observed/stale/unbound/unknown projection を壊さない | `delivery_status_projection_distinguishes_pending_observed_and_blocked`、`fast_control_and_status_return_typed_evidence`、`observe_fails_closed_on_stale_generation` を含む PC-C4-06 lane。internal strip target は `unbound`/typed block のまま `trace_key:null` | Pass（PC-C4-06 lane） |
| unrouted probe evidence を成功へ潰さない | `probe_evidence_shares_delivery_trace_identity` で unknown target の `record_probe` が `false`、trace 非生成を assert | Pass（PC-C4-06 lane） |
| channel mismatch は承認待ち、未承認で DSP conversion なし | workspace test 内 `routing_gesture_channel_mismatch_requires_explicit_consent` を含む `mise run test synvelis-workspace` | Pass（workspace lane、25/25 in `sf_05_s2` を含む 535/535） |
| 新旧 graph/plugin capability/frame base/clock で古い raw param id を誤配送しない | `ctl_02`、transport observation、TR dispatch oracle、RT trace adapter lanesを含む player targeted tests | Pass（39/39） |
| MIDI replacement plan が preserved parameter evidence を偽 expired にしない | `trace_c3_05_midi_replacement_preserves_param_correlation` — MIDI replacement generation へ prepared/dispatch correlation が移ることを assert | Pass（player targeted lane内） |
| RT allocation-free 契約 | `trace_c3_05_rt`（targeted lane）および workspace-wide `mise run test-rt` | targeted lane Pass、workspace-wide lane も Pass（178/178） |
| real plugin ABI L1 non-regression | `mise run test-pc-c4-l1` | Pass（real ABI binding 2/2、RT allocation-free/non-blocking contract 2/2） |

## NotRun / Deferred

real GUI-L2、pixel/input、OS/3OS 横断、real external hardware、AudioLens 連携、Inspector/Mixer の新規視覚表現は本 slice の完了条件ではなく NotRun/Deferred のまま。上記の Pass は merge 後 required CI の代替ではない。

## 実装証拠の要点

- `RoutingControlDispatch` は attach/sync 対象 generation に一致する published `RoutingSourceMap` を要求し、なければ `ControlDispatchError::SourceMap` で fail-closed する。
- production node surface は `DispatchTraceAdapter` を所有し、adapter が唯一の node report drain owner として `ParamDispatch` を wrap する。
- probe lifecycle は `ProbeTraceBridge`、trace record/read は control surface に残し、app composition root の `SessionProbeTracePort` が両者を合成する。第二の dispatcher owner や raw node/param reverse map は作らない。
- `ControlDeliveryStatus.trace_key` と probe wire projection は存在する evidence のみを写し、unbound internal target・unrouted probe・missing trace では `null`/`false` を保持する。

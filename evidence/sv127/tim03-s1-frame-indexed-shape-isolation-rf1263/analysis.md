# TIM-03 S1 frame-indexed shape isolation analysis (ruviform#1263 revalidation)

## 結論

ruviform pin を `3c878bd4` → `52c99529`（ruviform main HEAD、PR #1264 = Fix #1263 `93b80f9d` を含む）へ更新して再検証した。

- **rf#1263 は解消**: pin `3c878bd4` で VST3/CLAP 同一 signature により Fail していた 4 lane 全てが Pass に回復した。
  - `test-tim03-s1-vst3` / `test-tim03-s1-clap`: 35/35 rows pass（旧 head で assert panic していた `W128/B0` scheduled click frame mismatch `[833]`/expected `[832]` を含む）。rows は `evidence/sv127/tim03-s1-arbitrary-interior-scheduling/{vst3,clap}.jsonl` に新 head 束縛で再生成された（`synvelis_sha=1d61199d`、`ruviform_resolved_revision=52c99529ff97ed04b7f1f1051591a98a22711587`）。旧 head rows は `prev-head-s1-rows/` に保存。
  - `test-tim03-production-transport` / `test-tim03-dynamic-musical-transport`: 4 tests 各 Pass。旧 Fail signature の `delta 3` は observed `[704]`/expected `[704]`、`undo` は `[640]`/`[640]` で一致（旧 `[705]`/`[641]` の +1 frame は消失）。
- `test-tim03-frame-boundary-matrix` は VST3/CLAP 両方で Pass を維持（rf#1261 解消状態を保持）。headless 4 binaries（7+8+21+10 tests）と real-ABI matrix（2 tests）全て `0 failed`。
- shape probe は両 ABI で 18/18 rows exact を維持（`rows-{vst3,clap}.jsonl` / `summary-{vst3,clap}.json`、pass 18 / fail 0 / inconclusive 0 / skip 0）。
- `test-tim03-transport` は旧 evidence と byte 同一 signature の既存 Fail（automation gain oracle、`tim03_l1_transport_application.rs:474`、4 tests、PCM block dump 一致）であり、本 pin 更新とは無関係。別 Issue 対象として継続記録する。

## upstream fix の機構（rf#1263 → PR #1264）

ruviform `93b80f9d`（merge `52c99529`）: `schedule_clicks`（CLAP `instrument_core.rs` / VST3 fixture 同型）は、ABI wire（2³¹-per-beat grid）由来の beat position から計算した click delta が整数 frame までの端数を 1 wire grid step（導出境界 `pos_den * rate * 60000 / 2³¹` remainder units、任意 epsilon ではない）以内に収まる場合、その整数 frame へ snap する。wire 由来でない `(position_ticks, ppqn)` fallback は従来の整数演算を bit-identical に維持し、真の端数は従来どおり ceiling semantics を保つ。synvelis#921 で観測された失敗例（3837/480 beats @93.75BPM → 真値 192 frames、wire 値 17166447411/2147483648 → 192.0000029 → 旧 `ceil` で 193）はこの snap で 192 に戻る。

## test-synvelis-app の一過性 Fail（正直な記録）

初回実行（lane-logs/test-synvelis-app.log、exit 101）で `plugin_dock_probe.rs` の `production_registry_vst3_test_gain_reaches_same_instance_open_attempt` が `stage_l1_fixture` 内の `sha256_hex` 読み取りで Windows os error 32（sharing violation）を返し panic した。失敗位置は fixture staging の file read であり、click scheduling・transport oracle とは無関係。直後の同一 canonical command 再実行（lane-logs/test-synvelis-app-rerun.log）は 612 tests / 95 binaries 全て Pass（当該 test も `ok`）。初回の fixture DLL は本 pin 更新で再 compile された直後であり、AV/indexer または並行 test の plugin host process による一時 lock が原因と推定される（inferred）。oracle 緩和・test 変更は行っていない。

## shape probe / s1 rows の扱い

- shape probe は `TIM03_S1_SHAPE_PROBE_DIR=evidence/sv127/tim03-s1-frame-indexed-shape-isolation-rf1263` で再実行し、`rows-{vst3,clap}.jsonl`（各 18 rows）と `summary-{vst3,clap}.json` を新 head 束縛で記録した。
- s1 arbitrary-interior-scheduling は canonical 出力先 `evidence/sv127/tim03-s1-arbitrary-interior-scheduling/{vst3,clap}.jsonl` が test により新 head rows（各 35/35 pass）で上書き再生成された。これは lane の通常出力であり、旧 head rows は git 履歴と本 dir の `prev-head-s1-rows/` に保持される。synvelis 側コード・oracle は変更していない（pin 更新のみ）。

## 残件

- `test-tim03-transport`: 既存 Fail（旧 evidence から継続、signature 不変）。別 Issue 対象。
- PR #921 / Issue #127 には上記を反映して更新する。rf#1263 起因の Fail は全て解消したため `(blocked)` 解除を判断する（test-tim03-transport の既存 Fail は本 PR 由来ではない）。

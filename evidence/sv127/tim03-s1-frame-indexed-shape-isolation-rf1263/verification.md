# TIM-03 S1 frame-indexed shape isolation verification (ruviform#1263 revalidation)

measurement head: `1d61199d`（ruviform pin bump `build(deps): bump ruviform pin to 52c99529`）。ruviform resolved revision は `52c99529ff97ed04b7f1f1051591a98a22711587`（`check-ruviform-rev` REV match、`sync-ui-deps` synced @ 52c99529ff）。OS は Windows、arch は x86_64。

## rootcause verdict（更新・3回目）

前回（pin `3c878bd4`）の blocker — ruviform#1263（rf#1262 の exact-position scheduling が ABI wire の 2³¹-per-beat 量子化ノイズを `ceil` にそのまま反映し、真の整数 frame click offset を +1 frame する）— は upstream PR #1264（fix `93b80f9d`、merge `52c99529`）で解消した。fixture は wire 由来 delta が整数 frame まで 1 wire grid step 以内なら整数 frame に snap し、tick fallback は bit-identical を維持する。

再検証では pin `3c878bd4` で VST3/CLAP 同一 signature により Fail した 4 lane 全てが Pass に回復した:

- `test-tim03-s1-vst3` / `test-tim03-s1-clap`: 35/35 rows pass。`W128/B0` の `[833]`/expected `[832]` mismatch を含む assert panic は消失。rows は `evidence/sv127/tim03-s1-arbitrary-interior-scheduling/{vst3,clap}.jsonl` に新 head 束縛で再生成（`synvelis_sha=1d61199d`、`ruviform_resolved_revision=52c99529…`）。旧 head rows は `prev-head-s1-rows/` に保存。
- `test-tim03-production-transport` / `test-tim03-dynamic-musical-transport`: 4 tests 各 Pass。`delta 3` observed `[704]`/expected `[704]`、`undo` `[640]`/`[640]`（旧 `[705]`/`[641]` の +1 frame は消失）。
- `test-tim03-frame-boundary-matrix`: VST3/CLAP 両方で Pass を維持（rf#1261 解消状態を保持、headless 46 + real-ABI 2 tests 全て `0 failed`）。
- shape probe: 両 ABI で 18/18 rows exact を維持。

## 正直な記録（pin 無関係の観測）

- `test-synvelis-app` 初回実行は exit 101: `plugin_dock_probe.rs` の fixture staging `sha256_hex` read が Windows os error 32（sharing violation）で panic。同一 canonical command の再実行は 612 tests / 95 binaries 全て Pass。pin 更新で fixture DLL が再 compile された直後の一時 file lock と推定（inferred）。lane ledger では rerun Pass として記録し、両 log を保持する。
- `test-tim03-transport` は旧 evidence と byte 同一 signature の既存 Fail（automation gain oracle、`tim03_l1_transport_application.rs:474`、4 tests、PCM block dump 一致）。本 pin 更新とは無関係で、別 Issue 対象として継続記録する。

## lane evidence

全 canonical lane の machine-readable ledger は `lane-ledger.jsonl`（64 lanes: lanes 1-22 は measurement head `1d61199d` の TIM-03/canonical 一式、lanes 23-64 は残り 14 workspace member の check/lint/test 補完で head `4cb7bcbd`、measurement surface は fixed-point check で `1d61199d` と同一と確認済み）。raw log/exit は `lane-logs/`。shape probe の rows/summaries は `rows-{vst3,clap}.jsonl` / `summary-{vst3,clap}.json`（`TIM03_S1_SHAPE_PROBE_DIR` override で本 dir に出力、新 head 束縛）。s1 rows は canonical path に新 head で再生成済み。synvelis 側コード・oracle は変更していない（pin 更新のみ）。

## 残件

- `test-tim03-transport`: 既存 Fail（旧 evidence から継続、signature 不変）。本 PR 由来ではない別 Issue 対象。
- rf#1263 起因の Fail は全て解消したため PR #921 の `(blocked)` 解除と本文更新を行う。

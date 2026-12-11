# TIM-03 S1 frame-indexed shape isolation verification (ruviform#1261 revalidation)

measurement head: `9f4f75c1`（ruviform pin bump `build(deps): bump ruviform pin to 3c878bd4`）。ruviform resolved revision は `3c878bd42a18480d312fa179ecdc06dcc318315f`（`check-ruviform-rev` REV match、`sync-ui-deps` synced @ 3c878bd4）。OS は Windows、arch は x86_64。

## rootcause verdict（更新）

前回（pin `b2526842`）の残 blocker — ruviform test fixture の click scheduling が exact f64 position を整数 adapter tick に再量子化する際の block 端またぎ二重発火（ruviform#1261）— は upstream PR #1262（fix `2520acb9`、merge `3c878bd4`）で解消した。fixture は `TransportInfo::exact_musical_position` の exact rational beat position で click を schedule する。

再検証では `test-tim03-frame-boundary-matrix` が VST3/CLAP 両方で Pass に回復した（`seek_derived_positive` W100: expected `[1800]` / observed `[1800]`、loop case `[1800,5000]` 一致、`1796` 二重発火は消失）。shape probe は両 ABI で 18/18 rows exact を維持した。

## 新規 upstream 依存（正直な記録）

rf#1262 の exact-position scheduling は、ABI wire（VST3 `projectTimeMusic` f64 / CLAP `song_pos_beats` 2³¹ fixed-point）経由で ~2⁻³¹ beat の量子化ノイズを fixture に持ち込む。真の click offset が厳密な整数 frame 数になるケース（project PPQN480 由来の非 2 冪位置 × 整数 frames-per-tick tempo）で `ceil` が +1 frame され、以下が VST3/CLAP 同一 signature で Fail した:

- `test-tim03-s1-vst3` / `test-tim03-s1-clap`: `W128/B0` scheduled click frame mismatch、observed `[833]` / expected `[832]`
- `test-tim03-production-transport` / `test-tim03-dynamic-musical-transport`: `delta 3` expected `[704]` / observed `[705]`、`undo` expected `[640]` / observed `[641]`

旧 tick-grid 経路の `round(beats*960)` 整数丸めがこのノイズを吸収していたため、前 pin では Pass していた。機構の詳細と切り分けは `analysis.md` を参照。upstream 起票: https://github.com/scarecrow173/ruviform/issues/1263

`test-tim03-transport` は旧 evidence と同一 signature の既存 Fail（automation gain oracle が 1 block late、`tim03_l1_transport_application.rs:474`）であり、本 pin 更新とは無関係。

## lane evidence

全 canonical lane の machine-readable ledger は `lane-ledger.jsonl`。raw log/exit は `lane-logs/`。shape probe の rows/summaries は `rows-{vst3,clap}.jsonl` / `summary-{vst3,clap}.json`（`TIM03_S1_SHAPE_PROBE_DIR` override で本 dir に出力、新 head 束縛）。s1 lane は assert で panic し rows を書き出さなかったため、`evidence/sv127/tim03-s1-arbitrary-interior-scheduling/{clap,vst3}.jsonl` は旧 head の 35/35 pass rows のまま未変更。synvelis 側コード・oracle は変更していない（pin 更新のみ）。

## 残件

- `test-tim03-s1-vst3` / `test-tim03-s1-clap` / `test-tim03-production-transport` / `test-tim03-dynamic-musical-transport`: ruviform#1263 の fixture 対応待ち。oracle 緩和・synvelis 側 workaround は行わない。
- `test-tim03-transport`: 既存 Fail（旧 evidence から継続）。別 Issue 対象。
- PR #921 / Issue #127 には上記を反映して更新する。canonical lane に upstream 要因の Fail が残るため `(blocked)` を維持する。

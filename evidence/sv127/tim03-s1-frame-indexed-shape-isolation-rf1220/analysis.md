# TIM-03 S1 frame-indexed shape isolation analysis (ruviform#1220 revalidation)

## 結論

旧 pin `0558d99eb596adfb554f585c0250af0dcf81820b` で特定した rootcause — `TempoMap::time_info` が exact beat position を project PPQN480 grid へ `Rounding::NearestEven` で投影し、per-call `TransportInfo` が quantized position を ABI adapter へ渡すこと — は upstream ruviform#1220（fix commits `e028ce1e` + `410a0d6c`）で解消された。`TransportInfo::exact_musical_position` が versioned `reserved` field に rational `BeatPosition` を載せ、VST3 host は `projectTimeMusic`、CLAP host は `song_pos_beats` を exact position から生成する。pin `b252684211675b7bcc1f5cfd0a0611f7858d9165` はこの fix を含む。

再検証の結果、shape probe は両 ABI で 18/18 rows exact（旧 evidence では 9 pass / 9 fail）、`tim03-s1-arbitrary-interior-scheduling` は両 ABI で 35/35 pass rows、`test-tim03-production-transport` / `test-tim03-dynamic-musical-transport` は各 4/4 Pass である。musical transport continuation の frame-indexed PCM slice を blocked としていた upstream blocker は解消済みと判定する。

## 新規検出: frame-boundary-matrix の fixture 二重発火

`mise run test-tim03-frame-boundary-matrix` は VST3/CLAP 両方で `seek_derived_positive` W100 が期待 `[1800]` に対し `[1796, 1800]` を返して Fail する（loop case も同型: `[1800,5000]` → `[1796,1800,4996,5000]`）。診断の結果、原因は synvelis 側でも PCM 経路でもなく、ruviform test fixture の click scheduling にある。

- #1220 により `projectTimeMusic` / `song_pos_beats` が exact rational beat position を運ぶようになった。
- fixture（`ruviform-plugin-test-vst3/src/events.rs` `ppq_to_ticks`、CLAP `block.rs` ~838）はこれを `round(beats * 960)` で整数 adapter tick に再量子化する。
- 旧経路では `musical.position_ticks` が要求 PPQN=480 grid に量子化済みで、fixture が見る位置は実質 480-grid（adapter tick では常に偶数）だった。新経路では 960-grid のより細かい量子化になる。
- W100 seek（bpm_milli=93750、32 frames/tick、block=100 frames）で beat boundary=7680 に対し、boundary 直前 call の真の開始位置は 7676.875 tick（残り 3.125 tick = 100 frames、call のちょうど外）。fixture は 7677 に丸めるため delta=3 tick=96 frames<100 と判定し offset 96 で早期 click（source 1596 → 出力 1796）を発火し、次 call でも offset 0 で発火（source 1600 → 出力 1800）する二重発火となる。
- 切り分け: VST3 host checkout で `projectTimeMusic` を legacy `position_ticks/ppqn` に一時強制すると同一テストが単一 click `[1800]` に戻ることを確認（検証後 revert 済み）。PCM 経路（`transpose_frame_output` / `resolve_frame_indexed_output`）は #1220 前後で意味的に不変であり、同時期の他 upstream 変更（warmup straddle ring coverage、docked GUI capability、generic L1 artifact runner）も本件と無関係。

この問題は upstream fixture の設計課題として scarecrow173/ruviform#1261 に起票した。fixture が整数 tick ではなく f64 beats / exact position で click 位置を計算するか、整数 tick 消費者向けの量子化契約を明文化する必要がある。oracle を緩める対応は行っていない。

## test-tim03-transport の扱い

test-tim03-transport（`tim03_l1_transport_application`）は旧 evidence dir（`tim03-s1-frame-indexed-shape-isolation/`）でも同一 signature で Fail だった既存の失敗であり、本 pin 更新による新規回帰ではない。automation gain 遷移 block の oracle が block 4 を期待するが実測では block 5 から gain が乗る（1 block late）。別件として記録し、本 slice の対象外とする。

## fmt-check

旧 evidence では `cargo fmt --all` が Windows os error 206（path too long）で InfrastructureFailure だったが、今回の `mise run fmt-check`（`tools/cargo-fmt-batched.mjs --check`、416 target roots / 2 rustfmt batches）は Pass した。環境起因の一時障害が解消されたものと判断する。

## 残件

- `test-tim03-frame-boundary-matrix` の恒久 fix は ruviform#1261 の fixture 側対応待ち。synvelis 側での回避・oracle 緩和は行わない。
- `test-tim03-transport` の automation gain oracle 失敗は別 Issue 対象として残る（旧 evidence から継続）。
- PR #921 の title/本文は本結果を反映して更新する。ruviform#1220 blocker は解消済みだが、ruviform#1261 が新たな upstream 依存として残る。
